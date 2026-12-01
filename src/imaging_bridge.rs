use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::clinical::{ClinicalError, patient_of_chart, writable_chart};
use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::parse_date;
use crate::db::Db;
use crate::documents::{self, DocumentError, DocumentKind, NewDocument};
use crate::integrations::{self, IntegrationKind};
use crate::permissions::{Access, Permission};

pub const INGEST_IMAGING_BRIDGE: &str = "ingest_imaging_bridge";
const DOCUMENT_TABLE: &str = "document";
const OFFICE_CHART_ROLE: &str = "office";
const ACTIVE_RECORD_STATE: &str = "active";
const PATH_SEPARATOR: char = '/';
const FORBIDDEN_FILE_CHARS: [char; 4] = ['/', '\\', ':', '\0'];
const FORBIDDEN_NAMES: [&str; 3] = ["", ".", ".."];
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeImageInput<'a> {
    pub chart_id: Option<&'a str>,
    pub patient_id: Option<&'a str>,
    pub teeth: &'a [&'a str],
    pub kind: DocumentKind,
    pub acquired_on: Option<NaiveDate>,
    pub provider_id: Option<&'a str>,
    pub procedure_id: Option<&'a str>,
    pub file_name: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestedImage {
    pub document_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub relative_path: String,
    pub checksum: String,
    pub kind: String,
    pub media_type: String,
    pub teeth: Vec<String>,
}

#[derive(Debug)]
pub enum ImagingBridgeError {
    MissingTarget,
    TargetMismatch,
    UnknownPatient,
    InvalidFileName,
    EmptyPayload,
    InvalidSidecar,
    Document(DocumentError),
    Io(io::ErrorKind),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ImagingBridgeError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl From<DocumentError> for ImagingBridgeError {
    fn from(failure: DocumentError) -> Self {
        Self::Document(failure)
    }
}

impl From<ImagingBridgeError> for CommandError {
    fn from(failure: ImagingBridgeError) -> Self {
        match failure {
            ImagingBridgeError::Database(failure) => CommandError::Database(failure),
            ImagingBridgeError::Document(DocumentError::Database(failure)) => {
                CommandError::Database(failure)
            }
            other => CommandError::ImagingBridge(other),
        }
    }
}

pub fn ingest_image(
    db: &Db,
    request: &CommandRequest,
    input: &BridgeImageInput,
) -> Result<IngestedImage, CommandError> {
    let patient_id = target_patient_id(db, input)?;
    let document_id = commands::run_refusable(
        db,
        INGEST_IMAGING_BRIDGE,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| ingest_in_tx(db, Some(request), input, command_id),
    )?;
    load_ingested_image(db, &document_id)
}

pub(crate) fn ingest_image_as_system(
    db: &Db,
    idempotency_key: &str,
    request_hash: &str,
    input: &BridgeImageInput,
) -> Result<IngestedImage, CommandError> {
    let document_id = commands::run_as_system(
        db,
        INGEST_IMAGING_BRIDGE,
        idempotency_key,
        request_hash,
        |db, _request, command_id| ingest_in_tx(db, None, input, command_id),
    )?;
    load_ingested_image(db, &document_id)
}

pub fn sync_imaging_drop(
    db: &Db,
    request: &CommandRequest,
    drop_directory: &Path,
) -> Result<Vec<IngestedImage>, CommandError> {
    commands::sign_in(db, request.user_id)?;
    if !crate::permissions::permits(db, request.user_id, &RECORD_CHART)? {
        return Err(CommandError::Forbidden {
            permission: Permission::ChartRecord,
        });
    }
    let canonical_drop = fs::canonicalize(drop_directory)
        .map_err(|failure| CommandError::ImagingBridge(ImagingBridgeError::Io(failure.kind())))?;
    let manifests = sidecar_manifests(&canonical_drop).map_err(CommandError::from)?;
    let mut ingested = Vec::new();
    for (index, manifest_path) in manifests.iter().enumerate() {
        let parsed = parse_sidecar(db, manifest_path).map_err(CommandError::from)?;
        let valid_name = validate_file_name(&parsed.file_name).map_err(CommandError::from)?;
        let image_path = canonical_drop.join(valid_name);
        let canonical_image = fs::canonicalize(&image_path).map_err(|failure| {
            CommandError::ImagingBridge(ImagingBridgeError::Io(failure.kind()))
        })?;
        if !canonical_image.starts_with(&canonical_drop) {
            return Err(CommandError::ImagingBridge(ImagingBridgeError::Document(
                DocumentError::PathOutsideChartFolder,
            )));
        }
        let bytes = fs::read(&canonical_image).map_err(|failure| {
            CommandError::ImagingBridge(ImagingBridgeError::Io(failure.kind()))
        })?;
        let tooth_refs: Vec<&str> = parsed.teeth.iter().map(String::as_str).collect();
        let key = format!("{}:{index}:{}", request.idempotency_key, parsed.file_name);
        let hash = format!("{}:{index}:{}", request.request_hash, parsed.file_name);
        let item_request = CommandRequest {
            user_id: request.user_id,
            idempotency_key: &key,
            request_hash: &hash,
        };
        let input = BridgeImageInput {
            chart_id: parsed.chart_id.as_deref(),
            patient_id: parsed.patient_id.as_deref(),
            teeth: &tooth_refs,
            kind: parsed.kind,
            acquired_on: parsed.acquired_on,
            provider_id: parsed.provider_id.as_deref(),
            procedure_id: parsed.procedure_id.as_deref(),
            file_name: &parsed.file_name,
            bytes: &bytes,
        };
        let stored = ingest_image(db, &item_request, &input)?;
        ingested.push(stored);
    }
    Ok(ingested)
}

struct ParsedSidecar {
    chart_id: Option<String>,
    patient_id: Option<String>,
    teeth: Vec<String>,
    kind: DocumentKind,
    acquired_on: Option<NaiveDate>,
    provider_id: Option<String>,
    procedure_id: Option<String>,
    file_name: String,
}

fn sidecar_manifests(drop_directory: &Path) -> Result<Vec<PathBuf>, ImagingBridgeError> {
    let mut paths = Vec::new();
    for entry in
        fs::read_dir(drop_directory).map_err(|failure| ImagingBridgeError::Io(failure.kind()))?
    {
        let entry = entry.map_err(|failure| ImagingBridgeError::Io(failure.kind()))?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn parse_sidecar(db: &Db, manifest_path: &Path) -> Result<ParsedSidecar, ImagingBridgeError> {
    let text = fs::read_to_string(manifest_path)
        .map_err(|failure| ImagingBridgeError::Io(failure.kind()))?;
    let valid: bool = db
        .conn()
        .query_row("SELECT json_valid(?1)", [&text], |row| row.get(0))?;
    if !valid {
        return Err(ImagingBridgeError::InvalidSidecar);
    }
    struct SidecarRow {
        chart_id: Option<String>,
        patient_id: Option<String>,
        kind_text: Option<String>,
        acquired_text: Option<String>,
        provider_id: Option<String>,
        procedure_id: Option<String>,
        file_name: Option<String>,
    }
    let SidecarRow {
        chart_id,
        patient_id,
        kind_text,
        acquired_text,
        provider_id,
        procedure_id,
        file_name,
    } = db.conn().query_row(
        "SELECT json_extract(?1, '$.chart_id'), json_extract(?1, '$.patient_id'), \
                json_extract(?1, '$.kind'), json_extract(?1, '$.acquired_on'), \
                json_extract(?1, '$.provider_id'), json_extract(?1, '$.procedure_id'), \
                json_extract(?1, '$.file_name')",
        [&text],
        |row| {
            Ok(SidecarRow {
                chart_id: row.get(0)?,
                patient_id: row.get(1)?,
                kind_text: row.get(2)?,
                acquired_text: row.get(3)?,
                provider_id: row.get(4)?,
                procedure_id: row.get(5)?,
                file_name: row.get(6)?,
            })
        },
    )?;
    let kind = kind_text
        .as_deref()
        .and_then(parse_document_kind)
        .ok_or(ImagingBridgeError::InvalidSidecar)?;
    let acquired_on = match acquired_text {
        None => None,
        Some(day) => Some(parse_date(&day).ok_or(ImagingBridgeError::InvalidSidecar)?),
    };
    let teeth_type: Option<String> =
        db.conn()
            .query_row("SELECT json_type(?1, '$.teeth')", [&text], |row| row.get(0))?;
    let teeth = match teeth_type.as_deref() {
        Some("array") => documents::teeth_in(db, &text, "$.teeth")?,
        None => {
            let single: Option<String> =
                db.conn()
                    .query_row("SELECT json_extract(?1, '$.tooth')", [&text], |row| {
                        row.get(0)
                    })?;
            single.into_iter().collect()
        }
        _ => return Err(ImagingBridgeError::InvalidSidecar),
    };
    let derived_file = manifest_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_owned);
    let file_name = file_name
        .or(derived_file)
        .ok_or(ImagingBridgeError::InvalidSidecar)?;
    Ok(ParsedSidecar {
        chart_id,
        patient_id,
        teeth,
        kind,
        acquired_on,
        provider_id,
        procedure_id,
        file_name,
    })
}

pub fn parse_document_kind(text: &str) -> Option<DocumentKind> {
    DocumentKind::ALL
        .into_iter()
        .find(|kind| kind.as_str() == text)
}

fn target_patient_id(db: &Db, input: &BridgeImageInput) -> rusqlite::Result<Option<String>> {
    if let Some(chart_id) = input.chart_id {
        return patient_of_chart(db, chart_id);
    }
    if let Some(patient_id) = input.patient_id {
        return db
            .conn()
            .query_row(
                "SELECT id FROM patient WHERE id = ?1",
                [patient_id],
                |row| row.get(0),
            )
            .optional();
    }
    Ok(None)
}

fn resolve_chart_id(db: &Db, input: &BridgeImageInput) -> Result<String, ImagingBridgeError> {
    match (input.chart_id, input.patient_id) {
        (None, None) => Err(ImagingBridgeError::MissingTarget),
        (Some(chart_id), None) => Ok(chart_id.to_string()),
        (None, Some(patient_id)) => {
            office_chart_of_patient(db, patient_id)?.ok_or(ImagingBridgeError::UnknownPatient)
        }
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

fn office_chart_of_patient(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2 AND record_state = ?3 \
             ORDER BY id LIMIT 1",
            params![patient_id, OFFICE_CHART_ROLE, ACTIVE_RECORD_STATE],
            |row| row.get(0),
        )
        .optional()
}

fn validate_file_name(file_name: &str) -> Result<&str, ImagingBridgeError> {
    let trimmed = file_name.trim();
    if trimmed != file_name
        || FORBIDDEN_NAMES.contains(&trimmed)
        || trimmed.contains(FORBIDDEN_FILE_CHARS)
        || trimmed.contains("..")
    {
        return Err(ImagingBridgeError::InvalidFileName);
    }
    Ok(trimmed)
}

fn ingest_in_tx(
    db: &Db,
    request: Option<&CommandRequest>,
    input: &BridgeImageInput,
    command_id: &Command,
) -> Result<String, ImagingBridgeError> {
    let file_name = validate_file_name(input.file_name)?;
    if input.bytes.is_empty() {
        return Err(ImagingBridgeError::EmptyPayload);
    }
    let chart_id = resolve_chart_id(db, input)?;
    let owner = writable_chart(db, &chart_id)
        .map_err(|failure| ImagingBridgeError::Document(DocumentError::Chart(failure)))?;
    let folder = documents::folder_of_chart(db, &chart_id)?;
    let share_root = documents::share_root(db)?;
    let expected_folder = share_root.join(&folder);
    if fs::symlink_metadata(&expected_folder).is_err() {
        fs::create_dir_all(&expected_folder)
            .map_err(|failure| ImagingBridgeError::Io(failure.kind()))?;
    }
    let real_folder = documents::real_chart_folder(db, &chart_id)?;
    let target_file = real_folder.join(file_name);
    let relative_path = format!("{folder}{PATH_SEPARATOR}{file_name}");
    if let Ok(meta) = fs::symlink_metadata(&target_file) {
        if meta.file_type().is_symlink() {
            return Err(ImagingBridgeError::Document(
                DocumentError::PathOutsideChartFolder,
            ));
        }
        return Err(ImagingBridgeError::Io(io::ErrorKind::AlreadyExists));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target_file)
        .map_err(|failure| ImagingBridgeError::Io(failure.kind()))?;
    if let Err(failure) = file.write_all(input.bytes) {
        let _ = fs::remove_file(&target_file);
        return Err(ImagingBridgeError::Io(failure.kind()));
    }
    drop(file);
    let created_new_file = true;
    let canonical_file =
        fs::canonicalize(&target_file).map_err(|failure| ImagingBridgeError::Io(failure.kind()))?;
    if !canonical_file.starts_with(&real_folder) || !canonical_file.starts_with(&share_root) {
        if created_new_file {
            let _ = fs::remove_file(&target_file);
        }
        return Err(ImagingBridgeError::Document(
            DocumentError::PathOutsideChartFolder,
        ));
    }
    let new_document = NewDocument {
        chart_id: &chart_id,
        relative_path: &relative_path,
        kind: input.kind,
        teeth: input.teeth,
        procedure_id: input.procedure_id,
        provider_id: input.provider_id,
        acquired_on: input.acquired_on,
    };
    let registered = match documents::append_registered_document(db, &new_document, command_id) {
        Ok(registered) => registered,
        Err(failure) => {
            if created_new_file {
                let _ = fs::remove_file(&target_file);
            }
            return Err(ImagingBridgeError::Document(failure));
        }
    };
    if let Some(request) = request {
        commands::audit_success(
            db,
            request,
            INGEST_IMAGING_BRIDGE,
            DOCUMENT_TABLE,
            &registered.document_id,
            Some(&owner.patient_id),
            command_id,
        )?;
    }
    if let Some(practice_id) = practice_of_patient(db, &owner.patient_id)? {
        integrations::mark_kind_sync_succeeded(
            db,
            &practice_id,
            IntegrationKind::Imaging,
            DOCUMENT_TABLE,
            &registered.document_id,
        )?;
    }
    Ok(registered.document_id)
}

fn practice_of_patient(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn load_ingested_image(db: &Db, document_id: &str) -> Result<IngestedImage, CommandError> {
    let document =
        documents::load_document(db, document_id)?.ok_or_else(commands::missing_command_error)?;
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
