use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::OptionalExtension;

use crate::chart_events::{self, NewEvent, StreamType};
use crate::clinical::{ClinicalError, patient_of_chart, writable_chart};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};
use crate::sha256::sha256_hex;

pub const REGISTER_DOCUMENT: &str = "register_document";
const CHART_DOCUMENTS: &str = "chart_documents";
const UNREGISTERED_FILES: &str = "unregistered_files";
const DOCUMENT_FILE: &str = "document_file";
const CHART_DOCUMENT_FILE: &str = "chart_document_file";
const DOCUMENT_TABLE: &str = "document";
pub(crate) const REGISTERED_EVENT: &str = "registered";
pub(crate) const REGISTERED_STATUS: &str = "registered";
const BMP_MEDIA_TYPE: &str = "image/bmp";
const BMP_MIN_LENGTH: usize = 14;
const BMP_RESERVED_BYTES: std::ops::Range<usize> = 6..10;
const ALLOWED_CONTROLS: [char; 4] = ['\t', '\n', '\r', '\x0C'];
const OCTET_STREAM: &str = "application/octet-stream";
const SCHEMA_VERSION: i64 = 1;
const PATH_SEPARATOR: char = '/';
pub(crate) const LISTING_ENTRY_LIMIT: usize = 10_000;
const FORBIDDEN_PATH_CHARACTERS: [char; 3] = ['\\', ':', '\0'];
const FORBIDDEN_SEGMENTS: [&str; 3] = ["", ".", ".."];
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const PROCEDURE_ENTERED_IN_ERROR: &str = "entered_in_error";
const STORED_DOCUMENT: &str = "stored_document";
const REPLAY_DOCUMENT: &str = "replay_document";
const VERIFY_DOCUMENT: &str = "verify_document";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewDocument<'a> {
    pub chart_id: &'a str,
    pub relative_path: &'a str,
    pub kind: DocumentKind,
    pub teeth: &'a [&'a str],
    pub procedure_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
    pub acquired_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    Radiograph,
    Photo,
    Scan,
    Form,
    PerioChart,
    Narrative,
    InsuranceCard,
    Cbct,
    Other,
}

impl DocumentKind {
    pub const ALL: [DocumentKind; 9] = [
        Self::Radiograph,
        Self::Photo,
        Self::Scan,
        Self::Form,
        Self::PerioChart,
        Self::Narrative,
        Self::InsuranceCard,
        Self::Cbct,
        Self::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Radiograph => "radiograph",
            Self::Photo => "photo",
            Self::Scan => "scan",
            Self::Form => "form",
            Self::PerioChart => "perio_chart",
            Self::Narrative => "narrative",
            Self::InsuranceCard => "insurance_card",
            Self::Cbct => "cbct",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegisteredDocument {
    pub document_id: String,
    pub patient_id: String,
    pub media_type: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentProjection {
    pub id: String,
    pub chart_id: String,
    pub relative_path: String,
    pub checksum: String,
    pub kind: String,
    pub media_type: String,
    pub status: String,
    pub teeth: Vec<String>,
    pub procedure_id: Option<String>,
    pub provider_id: Option<String>,
    pub acquired_on: Option<NaiveDate>,
    pub last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDocument {
    pub id: String,
    pub kind: String,
    pub media_type: String,
    pub status: String,
    pub teeth: Vec<String>,
    pub procedure_id: Option<String>,
    pub provider_name: Option<String>,
    pub acquired_on: Option<NaiveDate>,
    pub registered_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFile {
    pub file_name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum DocumentError {
    Chart(ClinicalError),
    ShareRootNotConfigured,
    PathNotRelativeToShare,
    PathOutsideChartFolder,
    PathEscapesShare,
    FileUnreadable(io::ErrorKind),
    AlreadyRegistered { document_id: String },
    UnknownDocument,
    BlankTooth,
    UnknownProcedure,
    ProcedureOnAnotherChart,
    ProcedureEnteredInError,
    UnknownProvider,
    ChecksumMismatch { recorded: String, actual: String },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for DocumentError {
    fn from(failure: rusqlite::Error) -> Self {
        DocumentError::Database(failure)
    }
}

impl From<DocumentError> for CommandError {
    fn from(failure: DocumentError) -> Self {
        match failure {
            DocumentError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Document(other),
        }
    }
}

pub fn register_document(
    db: &Db,
    request: &CommandRequest,
    document: &NewDocument,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, document.chart_id)?;
    commands::run_refusable(
        db,
        REGISTER_DOCUMENT,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| register(db, request, document, command_id),
    )
}

fn document_target(document_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: DOCUMENT_TABLE,
        id: document_id,
    }
}

pub fn chart_documents(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<ListedDocument>, CommandError> {
    commands::read(
        db,
        reader,
        CHART_DOCUMENTS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| listed_documents(db, chart_id),
    )
}

fn listed_documents(db: &Db, chart_id: &str) -> Result<Vec<ListedDocument>, DocumentError> {
    folder_of_chart(db, chart_id)?;
    let created = chart_events::creating_event_join("created", StreamType::Document, "document.id");
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare(&format!(
        "SELECT document.id, document.kind, document.media_type, document.status, document.teeth, \
                document.procedure_id, provider.name, document.acquired_on, created.recorded_at \
         FROM document {created} \
         LEFT JOIN provider ON provider.id = document.provider_id \
         WHERE document.chart_id IN ({charts}) \
         ORDER BY created.position DESC"
    ))?;
    let rows = statement
        .query_map([chart_id], |row| {
            let acquired_on: Option<SqlDate> = row.get(7)?;
            let registered_at: SqlInstant = row.get(8)?;
            Ok((
                ListedDocument {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    media_type: row.get(2)?,
                    status: row.get(3)?,
                    teeth: Vec::new(),
                    procedure_id: row.get(5)?,
                    provider_name: row.get(6)?,
                    acquired_on: acquired_on.map(|day| day.0),
                    registered_at: registered_at.0,
                },
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(document, teeth)| {
            Ok(ListedDocument {
                teeth: teeth_in(db, &teeth, "$")?,
                ..document
            })
        })
        .collect()
}

pub(crate) fn folder_of_chart(db: &Db, chart_id: &str) -> Result<String, DocumentError> {
    db.conn()
        .query_row(
            "SELECT document_folder FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(DocumentError::Chart(ClinicalError::UnknownChart))
}

pub fn unregistered_files(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<String>, CommandError> {
    unregistered_files_up_to(db, reader, chart_id, LISTING_ENTRY_LIMIT)
}

pub fn unregistered_files_up_to(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    entry_limit: usize,
) -> Result<Vec<String>, CommandError> {
    commands::read(
        db,
        reader,
        UNREGISTERED_FILES,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| files_not_registered(db, chart_id, entry_limit),
    )
}

pub(crate) fn files_not_registered(
    db: &Db,
    chart_id: &str,
    entry_limit: usize,
) -> Result<Vec<String>, DocumentError> {
    let folder = folder_of_chart(db, chart_id)?;
    let root = share_root(db)?;
    if fs::symlink_metadata(root.join(&folder)).is_err() {
        return Ok(Vec::new());
    }
    let directory = real_chart_folder(db, chart_id)?;
    let mut names = Vec::new();
    let mut remaining = entry_limit;
    list_files(&directory, &folder, &mut remaining, &mut names)?;
    names.sort();
    let mut unregistered = Vec::new();
    for path in names {
        if document_at_path(db, &path)?.is_none() {
            unregistered.push(path);
        }
    }
    Ok(unregistered)
}

fn list_files(
    directory: &Path,
    relative: &str,
    remaining: &mut usize,
    names: &mut Vec<String>,
) -> Result<(), DocumentError> {
    for entry in fs::read_dir(directory).map_err(unreadable)? {
        if *remaining == 0 {
            return Ok(());
        }
        *remaining -= 1;
        let entry = entry.map_err(unreadable)?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let kind = entry.file_type().map_err(unreadable)?;
        let path = format!("{relative}{PATH_SEPARATOR}{name}");
        if kind.is_file() {
            names.push(path);
        } else if kind.is_dir() {
            list_files(&entry.path(), &path, remaining, names)?;
        }
    }
    Ok(())
}

pub fn document_file(
    db: &Db,
    reader: &Reader,
    document_id: &str,
) -> Result<DocumentFile, CommandError> {
    commands::read_or_audit_failure(
        db,
        reader,
        DOCUMENT_FILE,
        VIEW_CHART,
        document_target(document_id),
        |db| checked_file(db, document_id),
        |failure| {
            matches!(failure, CommandError::Document(inner)
                if !matches!(inner, DocumentError::UnknownDocument))
        },
    )
}

pub fn chart_document_file(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    document_id: &str,
) -> Result<DocumentFile, CommandError> {
    commands::read_or_audit_failure(
        db,
        reader,
        CHART_DOCUMENT_FILE,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| checked_chart_file(db, chart_id, document_id),
        |failure| {
            matches!(failure, CommandError::Document(inner)
                if !matches!(inner, DocumentError::UnknownDocument))
        },
    )
}

fn checked_chart_file(
    db: &Db,
    chart_id: &str,
    document_id: &str,
) -> Result<DocumentFile, DocumentError> {
    let document = load_document(db, document_id)?.ok_or(DocumentError::UnknownDocument)?;
    if document.chart_id != chart_id {
        return Err(DocumentError::UnknownDocument);
    }
    checked_file(db, document_id)
}

pub(crate) fn checked_file(db: &Db, document_id: &str) -> Result<DocumentFile, DocumentError> {
    let document = load_document(db, document_id)?.ok_or(DocumentError::UnknownDocument)?;
    let bytes = read_chart_file(db, &document.chart_id, &document.relative_path)?;
    let actual = sha256_hex(&bytes);
    if actual != document.checksum {
        return Err(DocumentError::ChecksumMismatch {
            recorded: document.checksum,
            actual,
        });
    }
    let file_name = document
        .relative_path
        .rsplit(PATH_SEPARATOR)
        .next()
        .unwrap_or_default()
        .to_string();
    Ok(DocumentFile {
        file_name,
        media_type: document.media_type,
        bytes,
    })
}

pub fn verify_document(db: &Db, reader: &Reader, document_id: &str) -> Result<(), CommandError> {
    commands::read(
        db,
        reader,
        VERIFY_DOCUMENT,
        VIEW_CHART,
        document_target(document_id),
        |db| checked_against_share(db, document_id),
    )
}

fn checked_against_share(db: &Db, document_id: &str) -> Result<(), DocumentError> {
    let document = load_document(db, document_id)?.ok_or(DocumentError::UnknownDocument)?;
    let actual = sha256_hex(&read_chart_file(
        db,
        &document.chart_id,
        &document.relative_path,
    )?);
    if actual == document.checksum {
        return Ok(());
    }
    Err(DocumentError::ChecksumMismatch {
        recorded: document.checksum,
        actual,
    })
}

pub fn stored_document(
    db: &Db,
    reader: &Reader,
    document_id: &str,
) -> Result<Option<DocumentProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_DOCUMENT,
        VIEW_CHART,
        document_target(document_id),
        |db| load_document(db, document_id),
    )
}

pub fn replay_document(
    db: &Db,
    reader: &Reader,
    document_id: &str,
) -> Result<Option<DocumentProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_DOCUMENT,
        VIEW_CHART,
        document_target(document_id),
        |db| chart_events::document::replay(db, document_id),
    )
}

pub(crate) fn load_document(
    db: &Db,
    document_id: &str,
) -> rusqlite::Result<Option<DocumentProjection>> {
    db.conn()
        .query_row(
            "SELECT id, chart_id, relative_path, checksum, kind, media_type, status, \
                    procedure_id, provider_id, acquired_on, last_event_id, teeth \
             FROM document WHERE id = ?1",
            [document_id],
            |row| {
                let acquired_on: Option<SqlDate> = row.get(9)?;
                let teeth: String = row.get(11)?;
                Ok((
                    DocumentProjection {
                        id: row.get(0)?,
                        chart_id: row.get(1)?,
                        relative_path: row.get(2)?,
                        checksum: row.get(3)?,
                        kind: row.get(4)?,
                        media_type: row.get(5)?,
                        status: row.get(6)?,
                        teeth: Vec::new(),
                        procedure_id: row.get(7)?,
                        provider_id: row.get(8)?,
                        acquired_on: acquired_on.map(|day| day.0),
                        last_event_id: row.get(10)?,
                    },
                    teeth,
                ))
            },
        )
        .optional()?
        .map(|(document, teeth)| {
            Ok(DocumentProjection {
                teeth: teeth_in(db, &teeth, "$")?,
                ..document
            })
        })
        .transpose()
}

fn registered_document_payload(
    document: &NewDocument,
    checksum: &str,
    media_type: &str,
) -> rusqlite::Result<String> {
    #[derive(serde::Serialize)]
    struct RegisteredPayload<'a> {
        relative_path: &'a str,
        checksum: &'a str,
        kind: &'a str,
        media_type: &'a str,
        teeth: Option<&'a [&'a str]>,
        procedure_id: Option<&'a str>,
        provider_id: Option<&'a str>,
        acquired_on: Option<String>,
    }
    crate::db::to_json(&RegisteredPayload {
        relative_path: document.relative_path,
        checksum,
        kind: document.kind.as_str(),
        media_type,
        teeth: (!document.teeth.is_empty()).then_some(document.teeth),
        procedure_id: document.procedure_id,
        provider_id: document.provider_id,
        acquired_on: document.acquired_on.map(date_text),
    })
}

pub(crate) fn teeth_in(_db: &Db, json: &str, path: &str) -> rusqlite::Result<Vec<String>> {
    let value: serde_json::Value = crate::db::from_json(json)?;
    let target = match path {
        "$" => Some(value),
        other => other
            .strip_prefix("$.")
            .and_then(|key| value.get(key).cloned()),
    };
    let Some(serde_json::Value::Array(items)) = target else {
        return Ok(Vec::new());
    };
    items
        .into_iter()
        .filter(|item| !item.is_null())
        .map(|item| match item {
            serde_json::Value::String(text) => Ok(text),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("unexpected JSON tooth value: {other}").into(),
            )),
        })
        .collect()
}

pub(crate) fn teeth_json<S: AsRef<str>>(_db: &Db, teeth: &[S]) -> rusqlite::Result<String> {
    let items: Vec<&str> = teeth.iter().map(AsRef::as_ref).collect();
    crate::db::to_json(&items)
}

fn require_links(db: &Db, document: &NewDocument) -> Result<(), DocumentError> {
    if document.teeth.iter().any(|tooth| tooth.trim().is_empty()) {
        return Err(DocumentError::BlankTooth);
    }
    if let Some(procedure_id) = document.procedure_id {
        require_chart_procedure(db, document.chart_id, procedure_id)?;
    }
    if let Some(provider_id) = document.provider_id {
        let known = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
            [provider_id],
            |row| row.get::<_, bool>(0),
        )?;
        if !known {
            return Err(DocumentError::UnknownProvider);
        }
    }
    Ok(())
}

fn require_chart_procedure(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
) -> Result<(), DocumentError> {
    let (owner, status): (String, String) = db
        .conn()
        .query_row(
            "SELECT chart_id, status FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(DocumentError::UnknownProcedure)?;
    if owner != chart_id {
        return Err(DocumentError::ProcedureOnAnotherChart);
    }
    if status == PROCEDURE_ENTERED_IN_ERROR {
        return Err(DocumentError::ProcedureEnteredInError);
    }
    Ok(())
}

pub(crate) fn chart_document_folder(db: &Db, chart_id: &str) -> Result<String, DocumentError> {
    folder_of_chart(db, chart_id)
}

pub(crate) fn append_generated_document(
    db: &Db,
    document: &NewDocument,
    bytes: &[u8],
    command_id: &Command,
) -> Result<RegisteredDocument, DocumentError> {
    let owner = writable_chart(db, document.chart_id).map_err(DocumentError::Chart)?;
    require_plain_relative_path(document.relative_path)?;
    require_in_chart_folder(db, document)?;
    require_links(db, document)?;
    let media_type = detect_media_type(bytes);
    if let Some(existing) = document_at_path(db, document.relative_path)? {
        return Ok(RegisteredDocument {
            document_id: existing,
            patient_id: owner.patient_id,
            media_type,
        });
    }
    if db.share_root().is_some() {
        write_chart_file(db, document.chart_id, document.relative_path, bytes)?;
    }
    let checksum = sha256_hex(bytes);
    let document_id = new_ulid(db)?;
    let payload = registered_document_payload(document, &checksum, media_type)?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: document.chart_id,
            stream_type: StreamType::Document,
            stream_id: &document_id,
            event_type: REGISTERED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(RegisteredDocument {
        document_id,
        patient_id: owner.patient_id,
        media_type,
    })
}

pub(crate) fn append_registered_document(
    db: &Db,
    document: &NewDocument,
    command_id: &Command,
) -> Result<RegisteredDocument, DocumentError> {
    let owner = writable_chart(db, document.chart_id).map_err(DocumentError::Chart)?;
    require_plain_relative_path(document.relative_path)?;
    require_in_chart_folder(db, document)?;
    require_links(db, document)?;
    if let Some(existing) = document_at_path(db, document.relative_path)? {
        return Err(DocumentError::AlreadyRegistered {
            document_id: existing,
        });
    }
    let bytes = read_chart_file(db, document.chart_id, document.relative_path)?;
    let checksum = sha256_hex(&bytes);
    let media_type = detect_media_type(&bytes);
    let document_id = new_ulid(db)?;
    let payload = registered_document_payload(document, &checksum, media_type)?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: document.chart_id,
            stream_type: StreamType::Document,
            stream_id: &document_id,
            event_type: REGISTERED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(RegisteredDocument {
        document_id,
        patient_id: owner.patient_id,
        media_type,
    })
}

fn register(
    db: &Db,
    request: &CommandRequest,
    document: &NewDocument,
    command_id: &Command,
) -> Result<String, DocumentError> {
    let registered = append_registered_document(db, document, command_id)?;
    commands::audit_success(
        db,
        request,
        REGISTER_DOCUMENT,
        DOCUMENT_TABLE,
        &registered.document_id,
        Some(&registered.patient_id),
        command_id,
    )?;
    Ok(registered.document_id)
}

fn detect_media_type(bytes: &[u8]) -> &'static str {
    match infer::get(bytes) {
        Some(kind) if kind.mime_type() != BMP_MEDIA_TYPE || has_bmp_header(bytes) => {
            kind.mime_type()
        }
        _ if is_plain_text(bytes) => "text/plain",
        _ => OCTET_STREAM,
    }
}

fn has_bmp_header(bytes: &[u8]) -> bool {
    bytes.len() >= BMP_MIN_LENGTH
        && bytes
            .get(BMP_RESERVED_BYTES)
            .is_some_and(|reserved| reserved.iter().all(|byte| *byte == 0))
}

fn is_plain_text(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && std::str::from_utf8(bytes).is_ok_and(|text| {
            text.chars()
                .all(|character| !is_disallowed_control(character))
        })
}

fn is_disallowed_control(character: char) -> bool {
    character.is_ascii_control() && !ALLOWED_CONTROLS.contains(&character)
}

fn require_plain_relative_path(relative_path: &str) -> Result<(), DocumentError> {
    let plain = !relative_path.contains(FORBIDDEN_PATH_CHARACTERS)
        && relative_path
            .split(PATH_SEPARATOR)
            .all(|segment| !FORBIDDEN_SEGMENTS.contains(&segment));
    if plain {
        Ok(())
    } else {
        Err(DocumentError::PathNotRelativeToShare)
    }
}

fn require_in_chart_folder(db: &Db, document: &NewDocument) -> Result<(), DocumentError> {
    let folder: String = db.conn().query_row(
        "SELECT document_folder FROM chart WHERE id = ?1",
        [document.chart_id],
        |row| row.get(0),
    )?;
    let inside = document
        .relative_path
        .strip_prefix(folder.as_str())
        .is_some_and(|rest| rest.starts_with(PATH_SEPARATOR));
    if inside {
        Ok(())
    } else {
        Err(DocumentError::PathOutsideChartFolder)
    }
}

fn document_at_path(db: &Db, relative_path: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM document WHERE relative_path = ?1",
            [relative_path],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn share_root(db: &Db) -> Result<PathBuf, DocumentError> {
    let root = db
        .share_root()
        .ok_or(DocumentError::ShareRootNotConfigured)?;
    fs::canonicalize(root).map_err(unreadable)
}

pub(crate) fn real_chart_folder(db: &Db, chart_id: &str) -> Result<PathBuf, DocumentError> {
    let root = share_root(db)?;
    let expected = root.join(folder_of_chart(db, chart_id)?);
    let real = fs::canonicalize(&expected).map_err(unreadable)?;
    if real == expected {
        Ok(real)
    } else {
        Err(DocumentError::PathOutsideChartFolder)
    }
}

fn write_chart_file(
    db: &Db,
    chart_id: &str,
    relative_path: &str,
    bytes: &[u8],
) -> Result<(), DocumentError> {
    let root = share_root(db)?;
    let expected = root.join(folder_of_chart(db, chart_id)?);
    if fs::symlink_metadata(&expected).is_err() {
        fs::create_dir_all(&expected).map_err(unreadable)?;
    }
    let folder = real_chart_folder(db, chart_id)?;
    let target = root.join(relative_path);
    let Some(parent) = target.parent() else {
        return Err(DocumentError::PathOutsideChartFolder);
    };
    if fs::canonicalize(parent).map_err(unreadable)? != folder {
        return Err(DocumentError::PathOutsideChartFolder);
    }
    fs::write(target, bytes).map_err(unreadable)
}

fn read_chart_file(db: &Db, chart_id: &str, relative_path: &str) -> Result<Vec<u8>, DocumentError> {
    let root = share_root(db)?;
    let folder = real_chart_folder(db, chart_id)?;
    let file = fs::canonicalize(root.join(relative_path)).map_err(unreadable)?;
    if !file.starts_with(&root) {
        return Err(DocumentError::PathEscapesShare);
    }
    if !file.starts_with(&folder) {
        return Err(DocumentError::PathOutsideChartFolder);
    }
    fs::read(file).map_err(unreadable)
}

fn unreadable(failure: io::Error) -> DocumentError {
    DocumentError::FileUnreadable(failure.kind())
}
