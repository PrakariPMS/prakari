pub(crate) mod claim;
pub(crate) mod document;
pub(crate) mod finding;
pub(crate) mod history;
pub(crate) mod lab_case;
pub(crate) mod note;
pub(crate) mod perio;
pub(crate) mod plan;
pub(crate) mod procedure;
mod targets;

use std::collections::BTreeSet;

use chrono::NaiveDateTime;
use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::commands::{self, Command, CommandError, ReadTarget, Reader};
use crate::dates::{SqlInstant, instant_text};
use crate::db::Db;
use crate::history::HistoryKind;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};
use crate::sha256::sha256_hex;

pub(crate) const EVENT_TABLE: &str = "chart_event";
const CHRONOLOGICAL_EVENTS: &str = "chronological_events";
const CREATING_EVENT_SEQ: i64 = 1;
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const HASH_ALGORITHM: &str = "sha256";
const NO_EVENTS_YET: i64 = 0;
const ABSENT_HASH: &str = "";
const OFFICE_CHART_ROLE: &str = "office";
const IMPORTED_CHART_ROLE: &str = "imported";
const ACTIVE_RECORD_STATE: &str = "active";
pub const COPIED_FROM_IMPORT_EVENT: &str = "copied_from_import";
const IMPORTED_FACT_STREAMS: [StreamType; 3] = [
    StreamType::Allergy,
    StreamType::Medication,
    StreamType::Problem,
];
const CHRONOLOGICAL_STREAMS: [StreamType; 6] = [
    StreamType::Procedure,
    StreamType::Finding,
    StreamType::Allergy,
    StreamType::Medication,
    StreamType::Problem,
    StreamType::Note,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamType {
    Procedure,
    Finding,
    Note,
    TreatmentPlan,
    Allergy,
    Medication,
    Problem,
    FamilyHistory,
    HistoryReview,
    Prescription,
    PerioExam,
    OrthoCase,
    Document,
    Claim,
    RiskFlag,
    VitalSign,
    LabCase,
}

impl StreamType {
    pub fn as_str(self) -> &'static str {
        match self {
            StreamType::Procedure => "procedure",
            StreamType::Finding => "finding",
            StreamType::Note => "note",
            StreamType::TreatmentPlan => plan::STREAM_NAME,
            StreamType::Allergy => "allergy",
            StreamType::Medication => "medication",
            StreamType::Problem => "problem",
            StreamType::FamilyHistory => "family_history",
            StreamType::HistoryReview => "history_review",
            StreamType::Prescription => "prescription",
            StreamType::PerioExam => "perio_exam",
            StreamType::OrthoCase => "ortho_case",
            StreamType::Document => "document",
            StreamType::Claim => "claim",
            StreamType::RiskFlag => "risk_flag",
            StreamType::VitalSign => "vital_sign",
            StreamType::LabCase => "lab_case",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewEvent<'a> {
    pub chart_id: &'a str,
    pub stream_type: StreamType,
    pub stream_id: &'a str,
    pub event_type: &'a str,
    pub schema_version: i64,
    pub payload: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    pub id: String,
    pub chart_id: String,
    pub stream_seq: i64,
    pub event_type: String,
    pub schema_version: i64,
    pub payload: String,
    pub recorded_at: String,
    pub user_id: String,
    pub command_id: String,
    pub hash_alg: String,
    pub prev_hash: Option<String>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartListEntry {
    pub event_id: String,
    pub stream_type: String,
    pub stream_id: String,
    pub event_type: String,
    pub recorded_at: String,
    pub user_id: String,
    pub provenance: Provenance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSource {
    pub chart_id: String,
    pub chart_name: String,
    pub event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provenance {
    Recorded,
    Unreviewed(ImportedSource),
    CopiedFromImport(ImportedSource),
}

struct ListedEvent {
    entry: ChartListEntry,
    position: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventAuthorship {
    pub user_id: String,
    pub recorded_at: NaiveDateTime,
    pub office_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CreatedStream {
    pub stream_type: String,
    pub stream_id: String,
    pub changed_after_command: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UndoableEvent {
    pub stream_id: String,
    pub event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmittedClaim {
    pub claim_id: String,
    pub chart_id: String,
    pub carrier_id: String,
    pub submitted_at: String,
}

pub fn append_event(
    db: &Db,
    command: &Command,
    recorded_at: NaiveDateTime,
    event: &NewEvent,
) -> rusqlite::Result<String> {
    let user_id = command.user_id();
    let id = new_ulid(db)?;
    let (previous_seq, prev_hash) = stream_tail(db, event)?;
    let stream_seq = previous_seq + 1;
    let recorded_at_text = instant_text(recorded_at);
    let hash = event_hash(
        prev_hash.as_deref(),
        event,
        stream_seq,
        &recorded_at_text,
        user_id,
    );
    db.conn().execute(
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM chart_event), \
                 ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            id,
            event.chart_id,
            event.stream_type.as_str(),
            event.stream_id,
            stream_seq,
            event.event_type,
            event.schema_version,
            event.payload,
            recorded_at_text,
            user_id,
            command.id(),
            HASH_ALGORITHM,
            prev_hash,
            hash,
        ],
    )?;
    project(
        db,
        event,
        &StoredEvent {
            id: id.clone(),
            chart_id: event.chart_id.to_string(),
            stream_seq,
            event_type: event.event_type.to_string(),
            schema_version: event.schema_version,
            payload: event.payload.to_string(),
            recorded_at: recorded_at_text,
            user_id: user_id.to_string(),
            command_id: command.id().to_string(),
            hash_alg: HASH_ALGORITHM.to_string(),
            prev_hash,
            hash,
        },
    )?;
    Ok(id)
}

fn project(db: &Db, event: &NewEvent, stored: &StoredEvent) -> rusqlite::Result<()> {
    match event.stream_type {
        StreamType::Procedure => procedure::project(db, event.stream_id, stored),
        StreamType::Finding => finding::project(db, event.stream_id, stored),
        StreamType::PerioExam => perio::project(db, event.stream_id, stored),
        StreamType::Note => note::project(db, event.stream_id, stored),
        StreamType::Document => document::project(db, event.stream_id, stored),
        StreamType::TreatmentPlan => plan::project(db, event.stream_id, stored),
        StreamType::Claim => claim::project(db, event.stream_id, stored),
        StreamType::LabCase => lab_case::project(db, event.stream_id, stored),
        StreamType::Allergy => history::project(db, HistoryKind::Allergy, event.stream_id, stored),
        StreamType::Medication => {
            history::project(db, HistoryKind::Medication, event.stream_id, stored)
        }
        StreamType::Problem => history::project(db, HistoryKind::Problem, event.stream_id, stored),
        StreamType::RiskFlag => {
            history::project(db, HistoryKind::RiskFlag, event.stream_id, stored)
        }
        StreamType::VitalSign => {
            history::project(db, HistoryKind::VitalSign, event.stream_id, stored)
        }
        _ => Ok(()),
    }
}

pub(crate) fn next_position(db: &Db) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM chart_event",
        [],
        |row| row.get(0),
    )
}

pub(crate) fn position_of(db: &Db, event_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT position FROM chart_event WHERE id = ?1",
        [event_id],
        |row| row.get(0),
    )
}

pub(crate) fn created_positions(
    db: &Db,
    chart_id: &str,
    stream_type: &str,
    created_type: &str,
) -> rusqlite::Result<Vec<(String, i64)>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare(&format!(
        "SELECT stream_id, position FROM chart_event \
         WHERE chart_id IN ({charts}) AND stream_type = ?2 AND type = ?3"
    ))?;
    statement
        .query_map(params![chart_id, stream_type, created_type], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

pub(crate) fn latest_recorded_at_among(
    db: &Db,
    stream_type: &str,
    stream_id: &str,
    first_type: &str,
    second_type: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT recorded_at FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND type IN (?3, ?4) \
             ORDER BY position DESC LIMIT 1",
            params![stream_type, stream_id, first_type, second_type],
            |row| row.get(0),
        )
        .optional()
}

pub fn read_stream(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
) -> rusqlite::Result<Vec<StoredEvent>> {
    let mut statement = db.conn().prepare(
        "SELECT id, chart_id, stream_seq, type, schema_version, payload, recorded_at, user_id, \
                command_id, hash_alg, prev_hash, hash \
         FROM chart_event WHERE stream_type = ?1 AND stream_id = ?2 ORDER BY stream_seq",
    )?;
    statement
        .query_map(params![stream_type.as_str(), stream_id], |row| {
            Ok(StoredEvent {
                id: row.get(0)?,
                chart_id: row.get(1)?,
                stream_seq: row.get(2)?,
                event_type: row.get(3)?,
                schema_version: row.get(4)?,
                payload: row.get(5)?,
                recorded_at: row.get(6)?,
                user_id: row.get(7)?,
                command_id: row.get(8)?,
                hash_alg: row.get(9)?,
                prev_hash: row.get(10)?,
                hash: row.get(11)?,
            })
        })?
        .collect()
}

pub fn chronological_events(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<ChartListEntry>, CommandError> {
    commands::read(
        db,
        reader,
        CHRONOLOGICAL_EVENTS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| events_in_order(db, chart_id),
    )
}

fn events_in_order(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<ChartListEntry>> {
    let mut listed = office_chart_events(db, chart_id)?;
    for event in imported_fact_events(db, chart_id)? {
        if copy_of(
            db,
            chart_id,
            &event.entry.stream_type,
            &event.entry.stream_id,
        )?
        .is_none()
        {
            listed.push(event);
        }
    }
    listed.sort_by_key(|event| event.position);
    Ok(listed.into_iter().map(|event| event.entry).collect())
}

pub(crate) fn copy_of(
    db: &Db,
    office_chart_id: &str,
    stream_type: &str,
    stream_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT copy.stream_id FROM chart_event copy \
             JOIN chart_event origin ON origin.id = json_extract(copy.payload, '$.source_event_id') \
             WHERE copy.chart_id = ?1 AND copy.type = ?2 \
               AND origin.stream_type = ?3 AND origin.stream_id = ?4 \
             LIMIT 1",
            params![
                office_chart_id,
                COPIED_FROM_IMPORT_EVENT,
                stream_type,
                stream_id
            ],
            |row| row.get(0),
        )
        .optional()
}

fn stream_list(stream_types: &[StreamType]) -> String {
    stream_types
        .iter()
        .map(|stream_type| format!("'{}'", stream_type.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn office_chart_events(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<ListedEvent>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT event.id, event.stream_type, event.stream_id, event.type, event.recorded_at, \
                event.user_id, event.position, source.id, source_chart.id, source_chart.name \
         FROM chart_event event JOIN chart ON chart.id = event.chart_id \
         {source} \
         WHERE event.chart_id = ?1 AND chart.role = ?2 AND event.stream_type IN ({streams})",
        source = copied_source_join("event"),
        streams = stream_list(&CHRONOLOGICAL_STREAMS),
    ))?;
    statement
        .query_map(params![chart_id, OFFICE_CHART_ROLE], |row| {
            let source = imported_source(row.get(7)?, row.get(8)?, row.get(9)?);
            listed_event(
                row,
                source.map_or(Provenance::Recorded, Provenance::CopiedFromImport),
            )
        })?
        .collect()
}

fn imported_fact_events(db: &Db, office_chart_id: &str) -> rusqlite::Result<Vec<ListedEvent>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT event.id, event.stream_type, event.stream_id, event.type, event.recorded_at, \
                event.user_id, event.position, imported.id, imported.name \
         FROM chart_event event \
         JOIN chart imported ON imported.id = event.chart_id \
         JOIN chart office ON office.patient_id = imported.patient_id \
         WHERE office.id = ?1 AND office.role = ?2 \
           AND imported.role = ?3 AND imported.record_state = ?4 \
           AND event.stream_type IN ({streams})",
        streams = stream_list(&IMPORTED_FACT_STREAMS),
    ))?;
    statement
        .query_map(
            params![
                office_chart_id,
                OFFICE_CHART_ROLE,
                IMPORTED_CHART_ROLE,
                ACTIVE_RECORD_STATE
            ],
            |row| {
                let source = ImportedSource {
                    chart_id: row.get(7)?,
                    chart_name: row.get(8)?,
                    event_id: row.get(0)?,
                };
                listed_event(row, Provenance::Unreviewed(source))
            },
        )?
        .collect()
}

fn listed_event(row: &rusqlite::Row, provenance: Provenance) -> rusqlite::Result<ListedEvent> {
    Ok(ListedEvent {
        entry: ChartListEntry {
            event_id: row.get(0)?,
            stream_type: row.get(1)?,
            stream_id: row.get(2)?,
            event_type: row.get(3)?,
            recorded_at: row.get(4)?,
            user_id: row.get(5)?,
            provenance,
        },
        position: row.get(6)?,
    })
}

pub(crate) fn imported_source(
    event_id: Option<String>,
    chart_id: Option<String>,
    chart_name: Option<String>,
) -> Option<ImportedSource> {
    Some(ImportedSource {
        chart_id: chart_id?,
        chart_name: chart_name?,
        event_id: event_id?,
    })
}

pub fn event_hash(
    prev_hash: Option<&str>,
    event: &NewEvent,
    stream_seq: i64,
    recorded_at: &str,
    user_id: &str,
) -> String {
    let mut encoding = Vec::new();
    let sequence = stream_seq.to_string();
    let schema_version = event.schema_version.to_string();
    let fields = [
        prev_hash.unwrap_or(ABSENT_HASH),
        event.chart_id,
        event.stream_type.as_str(),
        event.stream_id,
        &sequence,
        event.event_type,
        &schema_version,
        event.payload,
        recorded_at,
        user_id,
    ];
    for field in fields {
        encoding.extend_from_slice(&(field.len() as u64).to_be_bytes());
        encoding.extend_from_slice(field.as_bytes());
    }
    sha256_hex(&encoding)
}

fn stream_tail(db: &Db, event: &NewEvent) -> rusqlite::Result<(i64, Option<String>)> {
    let tail = db
        .conn()
        .query_row(
            "SELECT stream_seq, hash FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 ORDER BY stream_seq DESC LIMIT 1",
            params![event.stream_type.as_str(), event.stream_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    Ok(match tail {
        Some((seq, hash)) => (seq, Some(hash)),
        None => (NO_EVENTS_YET, None),
    })
}

pub(crate) fn creating_event_join(
    alias: &str,
    stream_type: StreamType,
    stream_id_column: &str,
) -> String {
    format!(
        "JOIN chart_event {alias} ON {alias}.stream_type = '{stream_type}' \
         AND {alias}.stream_id = {stream_id_column} AND {alias}.stream_seq = {CREATING_EVENT_SEQ}",
        stream_type = stream_type.as_str(),
    )
}

pub(crate) fn copied_source_join(event_alias: &str) -> String {
    format!(
        "LEFT JOIN chart_event source \
           ON {event_alias}.type = '{COPIED_FROM_IMPORT_EVENT}' \
          AND source.id = json_extract({event_alias}.payload, '$.source_event_id') \
         LEFT JOIN chart source_chart ON source_chart.id = source.chart_id"
    )
}

const AUTHORSHIP: &str = "SELECT event.user_id, event.recorded_at, \
            COALESCE(procedure.office_id, patient.home_office_id) \
     FROM chart_event event \
     JOIN chart ON chart.id = event.chart_id \
     JOIN patient ON patient.id = chart.patient_id \
     LEFT JOIN procedure ON event.stream_type = ?1 AND procedure.id = event.stream_id";

pub(crate) fn authorship_of_stream(
    db: &Db,
    stream_type: &str,
    stream_id: &str,
) -> rusqlite::Result<Option<EventAuthorship>> {
    authorship(
        db,
        "event.stream_seq = 1 AND event.stream_type = ?2 AND event.stream_id = ?3",
        &[stream_type, stream_id],
    )
}

pub(crate) fn authorship_of_command(
    db: &Db,
    command_id: &str,
) -> rusqlite::Result<Option<EventAuthorship>> {
    authorship(db, "event.command_id = ?2", &[command_id])
}

fn authorship(db: &Db, filter: &str, values: &[&str]) -> rusqlite::Result<Option<EventAuthorship>> {
    let bound = std::iter::once(StreamType::Procedure.as_str()).chain(values.iter().copied());
    db.conn()
        .query_row(
            &format!("{AUTHORSHIP} WHERE {filter} ORDER BY event.recorded_at LIMIT 1"),
            params_from_iter(bound),
            |row| {
                Ok(EventAuthorship {
                    user_id: row.get(0)?,
                    recorded_at: row.get::<_, SqlInstant>(1)?.0,
                    office_id: row.get(2)?,
                })
            },
        )
        .optional()
}

pub fn charts_touched_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT DISTINCT chart_id FROM chart_event WHERE command_id = ?1")?;
    statement
        .query_map([command_id], |row| row.get(0))?
        .collect()
}

pub(crate) fn patient_charted_by(
    db: &Db,
    command_id: &str,
    stream_types: &[StreamType],
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT chart.patient_id FROM chart_event event \
                 JOIN chart ON chart.id = event.chart_id \
                 WHERE event.command_id = ?1 AND event.stream_type IN ({streams}) \
                 ORDER BY event.stream_type, event.stream_id LIMIT 1",
                streams = stream_list(stream_types),
            ),
            [command_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn streams_created_by(
    db: &Db,
    command_id: &str,
    stream_types: &[StreamType],
) -> rusqlite::Result<Vec<CreatedStream>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT created.stream_type, created.stream_id, \
                EXISTS (SELECT 1 FROM chart_event later \
                        WHERE later.stream_type = created.stream_type \
                          AND later.stream_id = created.stream_id \
                          AND later.stream_seq > (SELECT MAX(own.stream_seq) FROM chart_event own \
                                                  WHERE own.stream_type = created.stream_type \
                                                    AND own.stream_id = created.stream_id \
                                                    AND own.command_id = created.command_id)) \
         FROM chart_event created \
         WHERE created.command_id = ?1 AND created.stream_seq = 1 \
           AND created.stream_type IN ({streams}) \
         ORDER BY created.stream_type, created.stream_id",
        streams = stream_list(stream_types),
    ))?;
    statement
        .query_map([command_id], |row| {
            Ok(CreatedStream {
                stream_type: row.get(0)?,
                stream_id: row.get(1)?,
                changed_after_command: row.get(2)?,
            })
        })?
        .collect()
}

pub(crate) fn first_payload_of_type(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
    event_type: &str,
) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT payload FROM chart_event \
         WHERE stream_type = ?1 AND stream_id = ?2 AND type = ?3 ORDER BY stream_seq LIMIT 1",
        params![stream_type.as_str(), stream_id, event_type],
        |row| row.get(0),
    )
}

pub(crate) fn latest_payload_text(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
    event_type: &str,
    json_path: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT json_extract(payload, ?4) FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND type = ?3 \
             ORDER BY stream_seq DESC LIMIT 1",
            params![stream_type.as_str(), stream_id, event_type, json_path],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn latest_signed_revision_body(
    db: &Db,
    note_id: &str,
    revision_event_type: &str,
    signed_event_type: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT json_extract(revision.payload, '$.body') \
             FROM chart_event signature \
             JOIN chart_event revision \
               ON revision.stream_type = signature.stream_type \
              AND revision.stream_id = signature.stream_id \
              AND revision.type = ?3 \
              AND revision.hash = json_extract(signature.payload, '$.revision_hash') \
             WHERE signature.stream_type = ?1 AND signature.stream_id = ?2 AND signature.type = ?4 \
             ORDER BY revision.stream_seq DESC LIMIT 1",
            params![
                StreamType::Note.as_str(),
                note_id,
                revision_event_type,
                signed_event_type
            ],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn event_with_hash(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
    event_type: &str,
    hash: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT id, hash_alg FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND type = ?3 AND hash = ?4",
            params![stream_type.as_str(), stream_id, event_type, hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) fn latest_review_listing_negative(
    db: &Db,
    chart_id: &str,
    list: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT event.user_id, event.recorded_at \
             FROM chart_event event, json_each(event.payload, '$.reviewed_negative') negative \
             WHERE event.stream_type = ?1 AND event.stream_id = ?2 AND negative.value = ?3 \
             ORDER BY event.stream_seq DESC LIMIT 1",
            params![StreamType::HistoryReview.as_str(), chart_id, list],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) fn latest_event_of_type(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
    event_type: &str,
) -> rusqlite::Result<Option<(String, SqlInstant)>> {
    db.conn()
        .query_row(
            "SELECT user.name, event.recorded_at FROM chart_event event \
             JOIN user ON user.id = event.user_id \
             WHERE event.stream_type = ?1 AND event.stream_id = ?2 AND event.type = ?3 \
             ORDER BY event.stream_seq DESC LIMIT 1",
            params![stream_type.as_str(), stream_id, event_type],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) struct LatestHistoryReview {
    pub user_name: String,
    pub recorded_at: String,
    pub lists: Vec<String>,
    pub patient_confirmed: bool,
    pub appointment_id: Option<String>,
}

pub(crate) fn latest_history_review(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<Option<LatestHistoryReview>> {
    db.conn()
        .query_row(
            "SELECT user.name, event.recorded_at, \
                    (SELECT group_concat(reviewed.value, ',') \
                     FROM json_each(event.payload, '$.reviewed') reviewed), \
                    COALESCE(json_extract(event.payload, '$.patient_confirmed'), 0), \
                    json_extract(event.payload, '$.appointment_id') \
             FROM chart_event event JOIN user ON user.id = event.user_id \
             WHERE event.stream_type = ?1 AND event.stream_id = ?2 \
             ORDER BY event.stream_seq DESC LIMIT 1",
            params![StreamType::HistoryReview.as_str(), chart_id],
            |row| {
                let lists: Option<String> = row.get(2)?;
                let confirmed: i64 = row.get(3)?;
                Ok(LatestHistoryReview {
                    user_name: row.get(0)?,
                    recorded_at: row.get(1)?,
                    lists: lists
                        .unwrap_or_default()
                        .split(',')
                        .filter(|list| !list.is_empty())
                        .map(str::to_string)
                        .collect(),
                    patient_confirmed: confirmed != 0,
                    appointment_id: row.get(4)?,
                })
            },
        )
        .optional()
}

pub(crate) fn unclosed_submitted_claims(
    db: &Db,
    submitted_event_type: &str,
    closed_event_type: &str,
) -> rusqlite::Result<Vec<SubmittedClaim>> {
    let mut statement = db.conn().prepare(
        "SELECT claim.id, claim.chart_id, claim.carrier_id, submitted.recorded_at \
         FROM claim \
         JOIN chart_event submitted ON submitted.stream_type = ?1 \
                                   AND submitted.stream_id = claim.id AND submitted.type = ?2 \
         WHERE NOT EXISTS (SELECT 1 FROM chart_event closed \
                           WHERE closed.stream_type = ?1 AND closed.stream_id = claim.id \
                             AND closed.type = ?3) \
         ORDER BY submitted.recorded_at, claim.id",
    )?;
    statement
        .query_map(
            params![
                StreamType::Claim.as_str(),
                submitted_event_type,
                closed_event_type
            ],
            |row| {
                Ok(SubmittedClaim {
                    claim_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    carrier_id: row.get(2)?,
                    submitted_at: row.get(3)?,
                })
            },
        )?
        .collect()
}

pub(crate) fn latest_command_id(
    db: &Db,
    stream_type: &str,
    stream_id: &str,
    excluded_event_type: &str,
) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT command_id FROM chart_event \
         WHERE stream_type = ?1 AND stream_id = ?2 AND type <> ?3 \
         ORDER BY stream_seq DESC LIMIT 1",
    )?;
    statement
        .query_row(
            params![stream_type, stream_id, excluded_event_type],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn stream_event_times(
    db: &Db,
    stream_type: StreamType,
    event_type: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT stream_id, recorded_at FROM chart_event \
         WHERE stream_type = ?1 AND type = ?2 \
         ORDER BY position ASC",
    )?;
    statement
        .query_map(params![stream_type.as_str(), event_type], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect()
}

pub(crate) fn stream_events_of_types(
    db: &Db,
    stream_type: StreamType,
    event_types: &[&str],
) -> rusqlite::Result<Vec<(String, String, String)>> {
    if event_types.is_empty() {
        return Ok(Vec::new());
    }
    let types_json = crate::db::to_json(event_types)?;
    let mut statement = db.conn().prepare(
        "SELECT stream_id, type, recorded_at FROM chart_event \
         WHERE stream_type = ?1 AND type IN (SELECT value FROM json_each(?2)) \
         ORDER BY stream_id, stream_seq ASC",
    )?;
    statement
        .query_map(params![stream_type.as_str(), types_json], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect()
}

pub(crate) fn stream_ids_with_event_between(
    db: &Db,
    stream_type: StreamType,
    event_type: &str,
    from_utc: &str,
    to_utc: &str,
) -> rusqlite::Result<BTreeSet<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT stream_id FROM chart_event \
         WHERE stream_type = ?1 AND type = ?2 AND recorded_at >= ?3 AND recorded_at <= ?4 \
         ORDER BY stream_id",
    )?;
    statement
        .query_map(
            params![stream_type.as_str(), event_type, from_utc, to_utc],
            |row| row.get(0),
        )?
        .collect()
}

pub(crate) fn first_event_time(
    db: &Db,
    stream_type: StreamType,
    stream_id: &str,
    event_type: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT recorded_at FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND type = ?3 \
             ORDER BY position ASC LIMIT 1",
            params![stream_type.as_str(), stream_id, event_type],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn recorded_at_of(db: &Db, event_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT recorded_at FROM chart_event WHERE id = ?1",
            [event_id],
            |row| row.get(0),
        )
        .optional()
}
