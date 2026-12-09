use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::api_clients::AuthenticatedApiClient;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::clinical::{ClinicalError, patient_of_chart, writable_chart};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::forms::FormError;
use crate::ids::new_ulid;
use crate::imaging_bridge::{INGEST_IMAGING_BRIDGE, ImagingBridgeError, IngestedImage};
use crate::integrations::{self, IntegrationKind};
use crate::lists;
use crate::permissions::{Access, Permission};
use crate::registration::RegistrationError;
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
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const EDIT_PATIENT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const SIGNED_FORM_FILE: &str = "signed_form_file";
const UNFILED_FORM_FILES: &str = "unfiled_form_files";
const COVERAGE_CARD_FILE: &str = "coverage_card_file";
const UNFILED_CARD_FILES: &str = "unfiled_card_files";
const PATIENT_TABLE: &str = "patient";
const FORM_ON_FILE_STATUS: &str = "on_file";
const OFFICE_CHART_ROLE: &str = "office";
const ACTIVE_RECORD_STATE: &str = "active";
const READ_BUFFER_BYTES: usize = 64 * 1024;
const PREALLOC_CAP_BYTES: usize = 16 * 1024 * 1024;
const FORBIDDEN_FILE_NAME_CHARS: [char; 4] = ['/', '\\', ':', '\0'];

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
    let raw_root = db.share_root().map(Path::to_path_buf);
    let names = scan_chart_folder_files(raw_root.as_deref(), &folder, entry_limit)?;
    Ok(filter_unregistered_paths(db, &folder, names)?)
}

fn scan_chart_folder_files(
    raw_root: Option<&Path>,
    folder: &str,
    entry_limit: usize,
) -> Result<Vec<String>, DocumentError> {
    let raw_root = raw_root.ok_or(DocumentError::ShareRootNotConfigured)?;
    let root = fs::canonicalize(raw_root).map_err(unreadable)?;
    let expected = root.join(folder);
    if fs::symlink_metadata(&expected).is_err() {
        return Ok(Vec::new());
    }
    let directory = fs::canonicalize(&expected).map_err(unreadable)?;
    if directory != expected {
        return Err(DocumentError::PathOutsideChartFolder);
    }
    let mut names = Vec::new();
    let mut remaining = entry_limit;
    list_files(&directory, folder, &mut remaining, &mut names)?;
    names.sort();
    Ok(names)
}

fn filter_unregistered_paths(
    db: &Db,
    chart_folder: &str,
    names: Vec<String>,
) -> rusqlite::Result<Vec<String>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let prefix_start = format!("{chart_folder}{PATH_SEPARATOR}");
    // ASCII '0' (0x30) immediately follows '/' (0x2F), bounding all paths under chart_folder/.
    let prefix_end = format!("{chart_folder}0");
    let mut statement = db.conn().prepare_cached(
        "SELECT relative_path FROM document \
         WHERE relative_path >= ?1 AND relative_path < ?2",
    )?;
    let registered: HashSet<String> = statement
        .query_map([&prefix_start, &prefix_end], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    Ok(names
        .into_iter()
        .filter(|path| !registered.contains(path))
        .collect())
}

fn is_ingest_temp_file(name: &str) -> bool {
    name.starts_with(".ingest-") && name.ends_with(".tmp")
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
            if !is_ingest_temp_file(&name) {
                names.push(path);
            }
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
    let chart_folder = folder_of_chart(db, &document.chart_id)?;
    let file_name = file_name_of(&document.relative_path);
    read_verified_file_from_disk(
        db.share_root(),
        &chart_folder,
        &document.relative_path,
        &document.checksum,
        file_name,
        document.media_type,
    )
}

fn file_name_of(relative_path: &str) -> String {
    relative_path
        .rsplit(PATH_SEPARATOR)
        .next()
        .unwrap_or_default()
        .to_string()
}

fn hex_sha256(digest: impl AsRef<[u8]>) -> String {
    let bytes = digest.as_ref();
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn read_verified_file_from_disk(
    raw_root: Option<&Path>,
    chart_folder: &str,
    relative_path: &str,
    expected_checksum: &str,
    file_name: String,
    media_type: String,
) -> Result<DocumentFile, DocumentError> {
    let raw_root = raw_root.ok_or(DocumentError::ShareRootNotConfigured)?;
    let root = fs::canonicalize(raw_root).map_err(unreadable)?;
    let expected_folder = root.join(chart_folder);
    let folder = fs::canonicalize(&expected_folder).map_err(unreadable)?;
    if folder != expected_folder {
        return Err(DocumentError::PathOutsideChartFolder);
    }
    let file_path = fs::canonicalize(root.join(relative_path)).map_err(unreadable)?;
    if !file_path.starts_with(&root) {
        return Err(DocumentError::PathEscapesShare);
    }
    if !file_path.starts_with(&folder) {
        return Err(DocumentError::PathOutsideChartFolder);
    }
    let path_meta = fs::symlink_metadata(&file_path).map_err(unreadable)?;
    if !path_meta.file_type().is_file() {
        return Err(DocumentError::FileUnreadable(io::ErrorKind::InvalidInput));
    }
    let mut file = fs::File::open(&file_path).map_err(unreadable)?;
    let fd_meta = file.metadata().map_err(unreadable)?;
    if !fd_meta.file_type().is_file() {
        return Err(DocumentError::FileUnreadable(io::ErrorKind::InvalidInput));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fd_meta.dev() != path_meta.dev() || fd_meta.ino() != path_meta.ino() {
            return Err(DocumentError::PathOutsideChartFolder);
        }
    }
    let capacity = usize::try_from(fd_meta.len())
        .ok()
        .map(|len| len.min(PREALLOC_CAP_BYTES))
        .unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; READ_BUFFER_BYTES];
    loop {
        let read = file.read(&mut buffer).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        bytes.extend_from_slice(&buffer[..read]);
    }
    let actual = hex_sha256(hasher.finalize());
    if actual != expected_checksum {
        return Err(DocumentError::ChecksumMismatch {
            recorded: expected_checksum.to_string(),
            actual,
        });
    }
    Ok(DocumentFile {
        file_name,
        media_type,
        bytes,
    })
}

enum DocumentReadScope {
    Document { document_id: String },
    Chart { chart_id: String },
    SignedForm { patient_id: String },
    CoverageCard { patient_id: String },
}

impl DocumentReadScope {
    fn operation(&self) -> &'static str {
        match self {
            DocumentReadScope::Document { .. } => DOCUMENT_FILE,
            DocumentReadScope::Chart { .. } => CHART_DOCUMENT_FILE,
            DocumentReadScope::SignedForm { .. } => SIGNED_FORM_FILE,
            DocumentReadScope::CoverageCard { .. } => COVERAGE_CARD_FILE,
        }
    }

    fn access(&self) -> Access<'static> {
        match self {
            DocumentReadScope::Document { .. } | DocumentReadScope::Chart { .. } => VIEW_CHART,
            DocumentReadScope::SignedForm { .. } | DocumentReadScope::CoverageCard { .. } => {
                VIEW_PATIENT
            }
        }
    }

    fn target(&self) -> ReadTarget<'_> {
        match self {
            DocumentReadScope::Document { document_id } => document_target(document_id),
            DocumentReadScope::Chart { chart_id } => ReadTarget::Chart(chart_id),
            DocumentReadScope::SignedForm { patient_id }
            | DocumentReadScope::CoverageCard { patient_id } => ReadTarget::Scope {
                table: PATIENT_TABLE,
                id: patient_id,
            },
        }
    }

    fn wrap_error(&self, error: DocumentError) -> CommandError {
        match self {
            DocumentReadScope::Document { .. } | DocumentReadScope::Chart { .. } => {
                CommandError::from(error)
            }
            DocumentReadScope::SignedForm { .. } => CommandError::from(FormError::from(error)),
            DocumentReadScope::CoverageCard { .. } => {
                CommandError::from(RegistrationError::from(error))
            }
        }
    }

    fn is_audited_failure(&self, failure: &CommandError) -> bool {
        match self {
            DocumentReadScope::Document { .. } | DocumentReadScope::Chart { .. } => {
                matches!(failure, CommandError::Document(inner) if !matches!(inner, DocumentError::UnknownDocument))
            }
            DocumentReadScope::SignedForm { .. } => {
                matches!(failure, CommandError::Form(FormError::Document(inner)) if !matches!(inner, DocumentError::UnknownDocument))
            }
            DocumentReadScope::CoverageCard { .. } => {
                matches!(failure, CommandError::Registration(RegistrationError::Document(inner)) if !matches!(inner, DocumentError::UnknownDocument))
            }
        }
    }
}

pub struct PendingDocumentRead {
    user_id: String,
    scope: DocumentReadScope,
    share_root: Option<PathBuf>,
    chart_folder: String,
    relative_path: String,
    expected_checksum: String,
    media_type: String,
    file_name: String,
}

pub struct PendingDocumentAudit {
    user_id: String,
    scope: DocumentReadScope,
    outcome: Result<DocumentFile, DocumentError>,
}

impl PendingDocumentRead {
    pub fn read_from_disk(self) -> PendingDocumentAudit {
        let outcome = read_verified_file_from_disk(
            self.share_root.as_deref(),
            &self.chart_folder,
            &self.relative_path,
            &self.expected_checksum,
            self.file_name,
            self.media_type,
        );
        PendingDocumentAudit {
            user_id: self.user_id,
            scope: self.scope,
            outcome,
        }
    }
}

impl PendingDocumentAudit {
    pub fn finish(self, db: &Db) -> Result<DocumentFile, CommandError> {
        let reader = Reader {
            user_id: &self.user_id,
        };
        let scope = self.scope;
        let outcome = self.outcome;
        commands::read_or_audit_failure(
            db,
            &reader,
            scope.operation(),
            scope.access(),
            scope.target(),
            |_db| outcome.map_err(|err| scope.wrap_error(err)),
            |failure| scope.is_audited_failure(failure),
        )
    }
}

fn pending_document_read_for(
    db: &Db,
    user_id: &str,
    scope: DocumentReadScope,
    document: DocumentProjection,
) -> Result<PendingDocumentRead, CommandError> {
    let chart_folder =
        folder_of_chart(db, &document.chart_id).map_err(|err| scope.wrap_error(err))?;
    let file_name = file_name_of(&document.relative_path);
    Ok(PendingDocumentRead {
        user_id: user_id.to_string(),
        scope,
        share_root: db.share_root().map(Path::to_path_buf),
        chart_folder,
        relative_path: document.relative_path,
        expected_checksum: document.checksum,
        media_type: document.media_type,
        file_name,
    })
}

pub fn prepare_document_file(
    db: &Db,
    reader: &Reader,
    document_id: &str,
) -> Result<PendingDocumentRead, CommandError> {
    let scope = DocumentReadScope::Document {
        document_id: document_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let document = load_document(db, document_id)?.ok_or(DocumentError::UnknownDocument)?;
    pending_document_read_for(db, reader.user_id, scope, document)
}

pub fn prepare_chart_document_file(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    document_id: &str,
) -> Result<PendingDocumentRead, CommandError> {
    let scope = DocumentReadScope::Chart {
        chart_id: chart_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let document = load_document(db, document_id)?.ok_or(DocumentError::UnknownDocument)?;
    if document.chart_id != chart_id {
        return Err(DocumentError::UnknownDocument.into());
    }
    pending_document_read_for(db, reader.user_id, scope, document)
}

pub fn prepare_signed_form_file(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    form_signature_id: &str,
) -> Result<PendingDocumentRead, CommandError> {
    let scope = DocumentReadScope::SignedForm {
        patient_id: patient_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let document_id: String = db
        .conn()
        .query_row(
            "SELECT form_signature.document_id \
             FROM form_signature \
             JOIN document ON document.id = form_signature.document_id \
             WHERE form_signature.id = ?1 \
               AND form_signature.patient_id = ?2 \
               AND form_signature.status = ?3 \
               AND document.kind = ?4 \
               AND document.status = ?5",
            params![
                form_signature_id,
                patient_id,
                FORM_ON_FILE_STATUS,
                DocumentKind::Form.as_str(),
                REGISTERED_STATUS,
            ],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(FormError::UnknownForm)?;
    let document = load_document(db, &document_id)?
        .ok_or_else(|| scope.wrap_error(DocumentError::UnknownDocument))?;
    pending_document_read_for(db, reader.user_id, scope, document)
}

pub fn prepare_coverage_card_file(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    coverage_id: &str,
    document_id: &str,
) -> Result<PendingDocumentRead, CommandError> {
    let scope = DocumentReadScope::CoverageCard {
        patient_id: patient_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let stored_document_id: String = db
        .conn()
        .query_row(
            "SELECT coverage_document.document_id \
             FROM coverage_document \
             JOIN chart ON chart.id = coverage_document.chart_id \
             JOIN document ON document.id = coverage_document.document_id \
             WHERE chart.patient_id = ?1 \
               AND chart.role = 'office' \
               AND coverage_document.coverage_id = ?2 \
               AND coverage_document.document_id = ?3 \
               AND document.status = ?4",
            params![patient_id, coverage_id, document_id, REGISTERED_STATUS],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(RegistrationError::UnknownCoverageCard)?;
    let document = load_document(db, &stored_document_id)?
        .ok_or_else(|| scope.wrap_error(DocumentError::UnknownDocument))?;
    pending_document_read_for(db, reader.user_id, scope, document)
}

enum FolderScanScope {
    ChartUnregistered { chart_id: String },
    UnfiledForms { patient_id: String },
    UnfiledCards { patient_id: String },
}

impl FolderScanScope {
    fn operation(&self) -> &'static str {
        match self {
            FolderScanScope::ChartUnregistered { .. } => UNREGISTERED_FILES,
            FolderScanScope::UnfiledForms { .. } => UNFILED_FORM_FILES,
            FolderScanScope::UnfiledCards { .. } => UNFILED_CARD_FILES,
        }
    }

    fn access(&self) -> Access<'static> {
        match self {
            FolderScanScope::ChartUnregistered { .. } => VIEW_CHART,
            FolderScanScope::UnfiledForms { .. } | FolderScanScope::UnfiledCards { .. } => {
                EDIT_PATIENT
            }
        }
    }

    fn target(&self) -> ReadTarget<'_> {
        match self {
            FolderScanScope::ChartUnregistered { chart_id } => ReadTarget::Chart(chart_id),
            FolderScanScope::UnfiledForms { patient_id }
            | FolderScanScope::UnfiledCards { patient_id } => ReadTarget::Scope {
                table: PATIENT_TABLE,
                id: patient_id,
            },
        }
    }

    fn wrap_error(&self, error: DocumentError) -> CommandError {
        match self {
            FolderScanScope::ChartUnregistered { .. } => CommandError::from(error),
            FolderScanScope::UnfiledForms { .. } => CommandError::from(FormError::from(error)),
            FolderScanScope::UnfiledCards { .. } => {
                CommandError::from(RegistrationError::from(error))
            }
        }
    }
}

pub struct PendingFolderScan {
    user_id: String,
    scope: FolderScanScope,
    share_root: Option<PathBuf>,
    chart_folder: String,
    entry_limit: usize,
}

pub struct PendingUnregisteredFilter {
    user_id: String,
    scope: FolderScanScope,
    chart_folder: String,
    outcome: Result<Vec<String>, DocumentError>,
}

impl PendingFolderScan {
    pub fn scan_disk(self) -> PendingUnregisteredFilter {
        let outcome = scan_chart_folder_files(
            self.share_root.as_deref(),
            &self.chart_folder,
            self.entry_limit,
        );
        PendingUnregisteredFilter {
            user_id: self.user_id,
            scope: self.scope,
            chart_folder: self.chart_folder,
            outcome,
        }
    }
}

impl PendingUnregisteredFilter {
    pub fn finish(self, db: &Db) -> Result<Vec<String>, CommandError> {
        let reader = Reader {
            user_id: &self.user_id,
        };
        let scope = self.scope;
        let chart_folder = self.chart_folder;
        let outcome = self.outcome;
        commands::read(
            db,
            &reader,
            scope.operation(),
            scope.access(),
            scope.target(),
            |db| {
                let names = outcome.map_err(|err| scope.wrap_error(err))?;
                filter_unregistered_paths(db, &chart_folder, names).map_err(CommandError::Database)
            },
        )
    }
}

pub fn prepare_unregistered_files(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<PendingFolderScan, CommandError> {
    let scope = FolderScanScope::ChartUnregistered {
        chart_id: chart_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let chart_folder = folder_of_chart(db, chart_id)?;
    Ok(PendingFolderScan {
        user_id: reader.user_id.to_string(),
        scope,
        share_root: db.share_root().map(Path::to_path_buf),
        chart_folder,
        entry_limit: LISTING_ENTRY_LIMIT,
    })
}

pub fn prepare_unfiled_form_files(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PendingFolderScan, CommandError> {
    let scope = FolderScanScope::UnfiledForms {
        patient_id: patient_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let (record_state, chart_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT patient.record_state, chart.id \
             FROM patient \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE patient.id = ?1",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(FormError::UnknownPatient)?;
    if record_state != ACTIVE_RECORD_STATE {
        return Err(FormError::PatientNotActive.into());
    }
    let chart_folder = folder_of_chart(db, &chart_id).map_err(|err| scope.wrap_error(err))?;
    Ok(PendingFolderScan {
        user_id: reader.user_id.to_string(),
        scope,
        share_root: db.share_root().map(Path::to_path_buf),
        chart_folder,
        entry_limit: LISTING_ENTRY_LIMIT,
    })
}

pub fn prepare_unfiled_card_files(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PendingFolderScan, CommandError> {
    let scope = FolderScanScope::UnfiledCards {
        patient_id: patient_id.to_string(),
    };
    commands::authorize_read(
        db,
        reader,
        scope.operation(),
        scope.access(),
        scope.target(),
    )?;
    let active: Option<String> = db
        .conn()
        .query_row(
            "SELECT patient.id FROM patient \
             WHERE patient.id = ?1 AND patient.record_state = ?2",
            params![patient_id, ACTIVE_RECORD_STATE],
            |row| row.get(0),
        )
        .optional()?;
    if active.is_none() {
        return Err(RegistrationError::UnknownPatient.into());
    }
    let chart_id =
        lists::office_chart_id(db, patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
    let chart_folder = folder_of_chart(db, &chart_id).map_err(|err| scope.wrap_error(err))?;
    Ok(PendingFolderScan {
        user_id: reader.user_id.to_string(),
        scope,
        share_root: db.share_root().map(Path::to_path_buf),
        chart_folder,
        entry_limit: LISTING_ENTRY_LIMIT,
    })
}

pub struct V1ImageIngestMeta {
    pub chart_id: Option<String>,
    pub patient_id: Option<String>,
    pub teeth: Vec<String>,
    pub kind: DocumentKind,
    pub acquired_on: Option<NaiveDate>,
    pub provider_id: Option<String>,
    pub procedure_id: Option<String>,
    pub file_name: String,
}

pub enum V1ImageIngestPlan {
    Replayed(IngestedImage),
    Write(PreparedImagingWrite),
    Refused(V1ImageIngestCommit),
}

pub struct PreparedImagingWrite {
    scoped_key: String,
    stage_id: String,
    chart_id: String,
    chart_folder: String,
    share_root: PathBuf,
    file_name: String,
    relative_path: String,
}

pub struct StagedImagingWrite {
    scoped_key: String,
    chart_id: String,
    root: PathBuf,
    real_folder: PathBuf,
    temp_file: PathBuf,
    target_file: PathBuf,
    relative_path: String,
    checksum: String,
    media_type: &'static str,
    placed_target: bool,
    committed: bool,
}

impl Drop for StagedImagingWrite {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temp_file);
            if self.placed_target {
                let _ = fs::remove_file(&self.target_file);
            }
        }
    }
}

pub enum V1ImageIngestCommit {
    Staged(StagedImagingWrite),
    Refused {
        scoped_key: String,
        error: Option<ImagingBridgeError>,
    },
}

impl V1ImageIngestCommit {
    fn scoped_key(&self) -> &str {
        match self {
            V1ImageIngestCommit::Staged(staged) => &staged.scoped_key,
            V1ImageIngestCommit::Refused { scoped_key, .. } => scoped_key,
        }
    }
}

fn validate_bridge_file_name(file_name: &str) -> Result<&str, ImagingBridgeError> {
    let trimmed = file_name.trim();
    if trimmed != file_name
        || FORBIDDEN_SEGMENTS.contains(&trimmed)
        || trimmed.contains(FORBIDDEN_FILE_NAME_CHARS)
        || trimmed.contains("..")
    {
        return Err(ImagingBridgeError::InvalidFileName);
    }
    Ok(trimmed)
}

fn resolve_bridge_chart_id(
    db: &Db,
    chart_id: Option<&str>,
    patient_id: Option<&str>,
) -> Result<String, ImagingBridgeError> {
    match (chart_id, patient_id) {
        (None, None) => Err(ImagingBridgeError::MissingTarget),
        (Some(chart_id), None) => Ok(chart_id.to_string()),
        (None, Some(patient_id)) => db
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2 AND record_state = ?3 \
                 ORDER BY id LIMIT 1",
                params![patient_id, OFFICE_CHART_ROLE, ACTIVE_RECORD_STATE],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(ImagingBridgeError::UnknownPatient),
        (Some(chart_id), Some(patient_id)) => {
            let owner = patient_of_chart(db, chart_id)?;
            match owner {
                Some(ref actual) if actual == patient_id => Ok(chart_id.to_string()),
                Some(_) => Err(ImagingBridgeError::TargetMismatch),
                None => Err(ImagingBridgeError::Document(DocumentError::Chart(
                    ClinicalError::UnknownChart,
                ))),
            }
        }
    }
}

fn load_ingested_bridge_image(db: &Db, document_id: &str) -> Result<IngestedImage, CommandError> {
    let document = load_document(db, document_id)?.ok_or_else(commands::missing_command_error)?;
    let patient_id =
        patient_of_chart(db, &document.chart_id)?.ok_or_else(commands::missing_command_error)?;
    Ok(IngestedImage {
        document_id: document.id,
        chart_id: document.chart_id,
        patient_id,
        relative_path: document.relative_path,
        checksum: document.checksum,
        kind: document.kind,
        media_type: document.media_type,
        teeth: document.teeth,
    })
}

pub fn prepare_v1_image_ingest(
    db: &Db,
    client: &AuthenticatedApiClient,
    idempotency_key: &str,
    request_hash: &str,
    meta: &V1ImageIngestMeta,
    bytes_empty: bool,
) -> Result<V1ImageIngestPlan, CommandError> {
    if !client.allows(Permission::ChartRecord, None) {
        return Err(CommandError::Forbidden {
            permission: Permission::ChartRecord,
        });
    }
    let scoped_key = format!("api_client:{}:{idempotency_key}", client.id);
    if let Some((_stored_id, stored_hash, stored_result)) = db
        .conn()
        .query_row(
            "SELECT id, request_hash, result FROM command \
             WHERE user_id = ?1 AND operation = ?2 AND idempotency_key = ?3",
            params![
                crate::db::SYSTEM_USER_ID,
                INGEST_IMAGING_BRIDGE,
                &scoped_key
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    {
        if stored_hash != request_hash {
            return Ok(V1ImageIngestPlan::Refused(V1ImageIngestCommit::Refused {
                scoped_key,
                error: None,
            }));
        }
        return Ok(V1ImageIngestPlan::Replayed(load_ingested_bridge_image(
            db,
            &stored_result,
        )?));
    }
    let preflight = (|| -> Result<(String, String, String, PathBuf), ImagingBridgeError> {
        let file_name = validate_bridge_file_name(&meta.file_name)?.to_string();
        if bytes_empty {
            return Err(ImagingBridgeError::EmptyPayload);
        }
        let chart_id =
            resolve_bridge_chart_id(db, meta.chart_id.as_deref(), meta.patient_id.as_deref())?;
        let _owner = writable_chart(db, &chart_id)
            .map_err(|failure| ImagingBridgeError::Document(DocumentError::Chart(failure)))?;
        let chart_folder = folder_of_chart(db, &chart_id)?;
        let share_root = db
            .share_root()
            .ok_or(ImagingBridgeError::Document(
                DocumentError::ShareRootNotConfigured,
            ))?
            .to_path_buf();
        Ok((file_name, chart_id, chart_folder, share_root))
    })();
    match preflight {
        Err(ImagingBridgeError::Database(err)) => Err(CommandError::Database(err)),
        Err(ImagingBridgeError::Document(DocumentError::Database(err))) => {
            Err(CommandError::Database(err))
        }
        Err(err) => Ok(V1ImageIngestPlan::Refused(V1ImageIngestCommit::Refused {
            scoped_key,
            error: Some(err),
        })),
        Ok((file_name, chart_id, chart_folder, share_root)) => {
            let stage_id = new_ulid(db)?;
            let relative_path = format!("{chart_folder}{PATH_SEPARATOR}{file_name}");
            Ok(V1ImageIngestPlan::Write(PreparedImagingWrite {
                scoped_key,
                stage_id,
                chart_id,
                chart_folder,
                share_root,
                file_name,
                relative_path,
            }))
        }
    }
}

impl PreparedImagingWrite {
    pub fn write_and_hash(self, bytes: &[u8]) -> V1ImageIngestCommit {
        let scoped_key = self.scoped_key;
        if bytes.is_empty() {
            return V1ImageIngestCommit::Refused {
                scoped_key,
                error: Some(ImagingBridgeError::EmptyPayload),
            };
        }
        let root = match fs::canonicalize(&self.share_root) {
            Ok(root) => root,
            Err(err) => {
                return V1ImageIngestCommit::Refused {
                    scoped_key,
                    error: Some(ImagingBridgeError::Document(unreadable(err))),
                };
            }
        };
        let expected_folder = root.join(&self.chart_folder);
        if fs::symlink_metadata(&expected_folder).is_err()
            && let Err(err) = fs::create_dir_all(&expected_folder)
        {
            return V1ImageIngestCommit::Refused {
                scoped_key,
                error: Some(ImagingBridgeError::Io(err.kind())),
            };
        }
        let real_folder = match fs::canonicalize(&expected_folder) {
            Ok(folder) => folder,
            Err(err) => {
                return V1ImageIngestCommit::Refused {
                    scoped_key,
                    error: Some(ImagingBridgeError::Document(unreadable(err))),
                };
            }
        };
        if real_folder != expected_folder {
            return V1ImageIngestCommit::Refused {
                scoped_key,
                error: Some(ImagingBridgeError::Document(
                    DocumentError::PathOutsideChartFolder,
                )),
            };
        }
        let temp_file = real_folder.join(format!(".ingest-{}.tmp", self.stage_id));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_file)
        {
            Ok(file) => file,
            Err(err) => {
                return V1ImageIngestCommit::Refused {
                    scoped_key,
                    error: Some(ImagingBridgeError::Io(err.kind())),
                };
            }
        };
        if let Err(err) = file.write_all(bytes) {
            let _ = fs::remove_file(&temp_file);
            return V1ImageIngestCommit::Refused {
                scoped_key,
                error: Some(ImagingBridgeError::Io(err.kind())),
            };
        }
        drop(file);
        let checksum = sha256_hex(bytes);
        let media_type = detect_media_type(bytes);
        let target_file = real_folder.join(&self.file_name);
        V1ImageIngestCommit::Staged(StagedImagingWrite {
            scoped_key,
            chart_id: self.chart_id,
            root,
            real_folder,
            temp_file,
            target_file,
            relative_path: self.relative_path,
            checksum,
            media_type,
            placed_target: false,
            committed: false,
        })
    }
}

fn place_staged_file(staged: &mut StagedImagingWrite) -> Result<(), ImagingBridgeError> {
    if let Ok(meta) = fs::symlink_metadata(&staged.target_file) {
        if meta.file_type().is_symlink() {
            return Err(ImagingBridgeError::Document(
                DocumentError::PathOutsideChartFolder,
            ));
        }
        return Err(ImagingBridgeError::Io(io::ErrorKind::AlreadyExists));
    }
    match fs::hard_link(&staged.temp_file, &staged.target_file) {
        Ok(()) => {
            let _ = fs::remove_file(&staged.temp_file);
        }
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            return Err(ImagingBridgeError::Io(io::ErrorKind::AlreadyExists));
        }
        Err(_) => {
            match fs::symlink_metadata(&staged.target_file) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(ImagingBridgeError::Document(
                        DocumentError::PathOutsideChartFolder,
                    ));
                }
                Ok(_) => {
                    return Err(ImagingBridgeError::Io(io::ErrorKind::AlreadyExists));
                }
                Err(meta_err) if meta_err.kind() == io::ErrorKind::NotFound => {}
                Err(meta_err) => {
                    return Err(ImagingBridgeError::Io(meta_err.kind()));
                }
            }
            fs::rename(&staged.temp_file, &staged.target_file)
                .map_err(|rename_err| ImagingBridgeError::Io(rename_err.kind()))?;
        }
    }
    staged.placed_target = true;
    let canonical_file =
        fs::canonicalize(&staged.target_file).map_err(|err| ImagingBridgeError::Io(err.kind()))?;
    if !canonical_file.starts_with(&staged.real_folder) || !canonical_file.starts_with(&staged.root)
    {
        return Err(ImagingBridgeError::Document(
            DocumentError::PathOutsideChartFolder,
        ));
    }
    Ok(())
}

pub fn commit_v1_image_ingest(
    db: &Db,
    client: &AuthenticatedApiClient,
    mut commit: V1ImageIngestCommit,
    request_hash: &str,
    meta: &V1ImageIngestMeta,
) -> Result<IngestedImage, CommandError> {
    if !client.allows(Permission::ChartRecord, None) {
        return Err(CommandError::Forbidden {
            permission: Permission::ChartRecord,
        });
    }
    let scoped_key = commit.scoped_key().to_string();
    let tooth_refs: Vec<&str> = meta.teeth.iter().map(String::as_str).collect();
    let document_id = commands::run_as_system(
        db,
        INGEST_IMAGING_BRIDGE,
        &scoped_key,
        request_hash,
        |db, _request, command_id| -> Result<String, ImagingBridgeError> {
            let staged = match &mut commit {
                V1ImageIngestCommit::Staged(staged) => staged,
                V1ImageIngestCommit::Refused { error, .. } => {
                    return Err(error
                        .take()
                        .unwrap_or(ImagingBridgeError::Io(io::ErrorKind::Other)));
                }
            };
            let owner = writable_chart(db, &staged.chart_id)
                .map_err(|failure| ImagingBridgeError::Document(DocumentError::Chart(failure)))?;
            place_staged_file(staged)?;
            let new_document = NewDocument {
                chart_id: &staged.chart_id,
                relative_path: &staged.relative_path,
                kind: meta.kind,
                teeth: &tooth_refs,
                procedure_id: meta.procedure_id.as_deref(),
                provider_id: meta.provider_id.as_deref(),
                acquired_on: meta.acquired_on,
            };
            require_plain_relative_path(new_document.relative_path)?;
            require_in_chart_folder(db, &new_document)?;
            require_links(db, &new_document)?;
            if let Some(existing) = document_at_path(db, new_document.relative_path)? {
                return Err(ImagingBridgeError::Document(
                    DocumentError::AlreadyRegistered {
                        document_id: existing,
                    },
                ));
            }
            let document_id = new_ulid(db)?;
            let payload =
                registered_document_payload(&new_document, &staged.checksum, staged.media_type)?;
            chart_events::append_event(
                db,
                command_id,
                db.now_utc(),
                &NewEvent {
                    chart_id: new_document.chart_id,
                    stream_type: StreamType::Document,
                    stream_id: &document_id,
                    event_type: REGISTERED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )
            .map_err(DocumentError::from)?;
            let practice_id: Option<String> = db
                .conn()
                .query_row(
                    "SELECT practice_id FROM patient WHERE id = ?1",
                    [&owner.patient_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(practice_id) = practice_id {
                integrations::mark_kind_sync_succeeded(
                    db,
                    &practice_id,
                    IntegrationKind::Imaging,
                    DOCUMENT_TABLE,
                    &document_id,
                )?;
            }
            Ok(document_id)
        },
    )?;
    if let V1ImageIngestCommit::Staged(staged) = &mut commit
        && staged.placed_target
    {
        staged.committed = true;
    }
    load_ingested_bridge_image(db, &document_id)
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
