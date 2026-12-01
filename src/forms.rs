use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, date_text, instant_text};
use crate::db::Db;
use crate::documents::{self, DocumentError, DocumentFile, DocumentKind, NewDocument};
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};

pub const FILE_SIGNED_FORM: &str = "file_signed_form";
pub const RECORD_HIPAA_REFUSAL: &str = "record_hipaa_refusal";
const PATIENT_FORMS: &str = "patient_forms";
const UNFILED_FORM_FILES: &str = "unfiled_form_files";
const SIGNED_FORM_FILE: &str = "signed_form_file";
const FORM_SIGNATURE_TABLE: &str = "form_signature";
const PATIENT_TABLE: &str = "patient";
const ACTIVE_STATE: &str = "active";
const ON_FILE_STATUS: &str = "on_file";
const DECLINED_STATUS: &str = "declined";
const REQUIRED_FORM_COUNT: u8 = 3;

const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const EDIT_PATIENT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FormType {
    HipaaAcknowledgment,
    FinancialPolicy,
    TreatmentConsent,
}

impl FormType {
    pub const ALL: [FormType; 3] = [
        Self::HipaaAcknowledgment,
        Self::FinancialPolicy,
        Self::TreatmentConsent,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HipaaAcknowledgment => "hipaa_acknowledgment",
            Self::FinancialPolicy => "financial_policy",
            Self::TreatmentConsent => "treatment_consent",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HipaaRefusalReason {
    PatientRefused,
    Emergency,
    CommunicationBarrier,
    Other,
}

impl HipaaRefusalReason {
    pub const ALL: [HipaaRefusalReason; 4] = [
        Self::PatientRefused,
        Self::Emergency,
        Self::CommunicationBarrier,
        Self::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PatientRefused => "patient_refused",
            Self::Emergency => "emergency",
            Self::CommunicationBarrier => "communication_barrier",
            Self::Other => "other",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormFiling<'a> {
    pub patient_id: &'a str,
    pub relative_path: &'a str,
    pub form_type: FormType,
    pub signer_name: &'a str,
    pub signer_person_id: Option<&'a str>,
    pub signed_on: NaiveDate,
    pub filed_from: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiledForm {
    pub form_signature_id: String,
    pub document_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HipaaRefusal<'a> {
    pub patient_id: &'a str,
    pub reason: HipaaRefusalReason,
    pub note: Option<&'a str>,
    pub signed_on: NaiveDate,
    pub filed_from: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRefusal {
    pub form_signature_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormStatus {
    OnFile {
        form_signature_id: String,
        document_id: String,
        signed_on: NaiveDate,
        signer_name: String,
        signer_person_id: Option<String>,
        filed_at: NaiveDateTime,
        filed_by: String,
        filed_from: String,
    },
    Declined {
        form_signature_id: String,
        refusal_reason: HipaaRefusalReason,
        refusal_note: Option<String>,
        signed_on: NaiveDate,
        filed_at: NaiveDateTime,
        filed_by: String,
        filed_from: String,
    },
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormSummary {
    pub form_type: FormType,
    pub status: FormStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientForms {
    pub forms: Vec<FormSummary>,
    pub missing_count: u8,
}

#[derive(Debug)]
pub enum FormError {
    UnknownPatient,
    PatientNotActive,
    UnknownForm,
    SignerNameBlank,
    SignerPersonUnknown,
    SignedOnInFuture,
    FiledFromBlank,
    Document(DocumentError),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for FormError {
    fn from(failure: rusqlite::Error) -> Self {
        FormError::Database(failure)
    }
}

impl From<DocumentError> for FormError {
    fn from(failure: DocumentError) -> Self {
        match failure {
            DocumentError::Database(failure) => FormError::Database(failure),
            other => FormError::Document(other),
        }
    }
}

impl From<ZoneError> for FormError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => FormError::Database(failure),
            other => FormError::Zone(other),
        }
    }
}

impl From<FormError> for CommandError {
    fn from(failure: FormError) -> Self {
        match failure {
            FormError::Database(failure) => CommandError::Database(failure),
            FormError::Zone(failure) => CommandError::Zone(failure),
            other => CommandError::Form(other),
        }
    }
}

struct PatientSubject {
    home_office_id: String,
    chart_id: String,
}

struct StoredFormRow {
    id: String,
    form_type: FormType,
    status: String,
    document_id: Option<String>,
    signer_name: Option<String>,
    signer_person_id: Option<String>,
    refusal_reason: Option<String>,
    refusal_note: Option<String>,
    signed_on: NaiveDate,
    filed_at: NaiveDateTime,
    filed_by: String,
    filed_from: String,
}

pub fn file_signed_form(
    db: &Db,
    request: &CommandRequest,
    filing: &FormFiling,
) -> Result<FiledForm, CommandError> {
    let form_signature_id = commands::run_refusable(
        db,
        FILE_SIGNED_FORM,
        request,
        EDIT_PATIENT,
        Some(filing.patient_id),
        |db, command_id| write_signed_form(db, request, filing, command_id),
    )?;
    let document_id: String = db.conn().query_row(
        "SELECT document_id FROM form_signature WHERE id = ?1",
        [&form_signature_id],
        |row| row.get(0),
    )?;
    Ok(FiledForm {
        form_signature_id,
        document_id,
    })
}

pub fn record_hipaa_refusal(
    db: &Db,
    request: &CommandRequest,
    refusal: &HipaaRefusal,
) -> Result<RecordedRefusal, CommandError> {
    let form_signature_id = commands::run_refusable(
        db,
        RECORD_HIPAA_REFUSAL,
        request,
        EDIT_PATIENT,
        Some(refusal.patient_id),
        |db, command_id| write_hipaa_refusal(db, request, refusal, command_id),
    )?;
    Ok(RecordedRefusal { form_signature_id })
}

pub fn patient_forms(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PatientForms, CommandError> {
    commands::read(
        db,
        reader,
        PATIENT_FORMS,
        VIEW_PATIENT,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| load_patient_forms(db, patient_id),
    )
}

pub fn unfiled_form_files(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Vec<String>, CommandError> {
    unfiled_form_files_up_to(db, reader, patient_id, documents::LISTING_ENTRY_LIMIT)
}

pub fn unfiled_form_files_up_to(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    entry_limit: usize,
) -> Result<Vec<String>, CommandError> {
    commands::read(
        db,
        reader,
        UNFILED_FORM_FILES,
        EDIT_PATIENT,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| {
            let subject = active_patient_subject(db, patient_id)?;
            documents::files_not_registered(db, &subject.chart_id, entry_limit)
                .map_err(FormError::from)
        },
    )
}

pub fn signed_form_file(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    form_signature_id: &str,
) -> Result<DocumentFile, CommandError> {
    commands::read_or_audit_failure(
        db,
        reader,
        SIGNED_FORM_FILE,
        VIEW_PATIENT,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| checked_form_file(db, patient_id, form_signature_id),
        |failure| {
            matches!(
                failure,
                CommandError::Form(FormError::Document(inner))
                    if !matches!(inner, DocumentError::UnknownDocument)
            )
        },
    )
}

pub(crate) fn missing_forms_count(db: &Db, patient_id: &str) -> rusqlite::Result<u8> {
    let patients = crate::patient_merge::merged_patient_ids_expr("form_signature.patient_id");
    let satisfied: i64 = db.conn().query_row(
        &format!(
            "SELECT COUNT(DISTINCT form_signature.form_type) \
             FROM form_signature \
             LEFT JOIN document ON document.id = form_signature.document_id \
             WHERE {patients} \
               AND (form_signature.status = ?2 \
                    OR (form_signature.status = ?3 AND document.status = ?4))"
        ),
        params![
            patient_id,
            DECLINED_STATUS,
            ON_FILE_STATUS,
            documents::REGISTERED_STATUS,
        ],
        |row| row.get(0),
    )?;
    Ok(
        REQUIRED_FORM_COUNT
            .saturating_sub(satisfied.clamp(0, i64::from(REQUIRED_FORM_COUNT)) as u8),
    )
}

pub(crate) fn missing_forms_counts_by_patient(
    db: &Db,
    patient_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, u8>> {
    if patient_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let placeholders = (4..4 + patient_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = db.conn().prepare(&format!(
        "SELECT form_signature.patient_id, COUNT(DISTINCT form_signature.form_type) \
         FROM form_signature \
         LEFT JOIN document ON document.id = form_signature.document_id \
         WHERE (form_signature.status = ?1 \
                OR (form_signature.status = ?2 AND document.status = ?3)) \
           AND form_signature.patient_id IN ({placeholders}) \
         GROUP BY form_signature.patient_id"
    ))?;
    let mut values: Vec<rusqlite::types::Value> = vec![
        DECLINED_STATUS.to_string().into(),
        ON_FILE_STATUS.to_string().into(),
        documents::REGISTERED_STATUS.to_string().into(),
    ];
    values.extend(
        patient_ids
            .iter()
            .cloned()
            .map(rusqlite::types::Value::from),
    );
    let satisfied: BTreeMap<String, u8> = statement
        .query_map(params_from_iter(values), |row| {
            let count: i64 = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                count.clamp(0, i64::from(REQUIRED_FORM_COUNT)) as u8,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(patient_ids
        .iter()
        .map(|id| {
            let have = satisfied.get(id).copied().unwrap_or(0);
            (id.clone(), REQUIRED_FORM_COUNT.saturating_sub(have))
        })
        .collect())
}

fn active_patient_subject(db: &Db, patient_id: &str) -> Result<PatientSubject, FormError> {
    let (record_state, home_office_id, chart_id): (String, String, String) = db
        .conn()
        .query_row(
            "SELECT patient.record_state, patient.home_office_id, chart.id \
             FROM patient \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
             WHERE patient.id = ?1",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or(FormError::UnknownPatient)?;
    if record_state != ACTIVE_STATE {
        return Err(FormError::PatientNotActive);
    }
    Ok(PatientSubject {
        home_office_id,
        chart_id,
    })
}

fn require_patient_exists(db: &Db, patient_id: &str) -> Result<(), FormError> {
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM patient WHERE id = ?1)",
        [patient_id],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(FormError::UnknownPatient)
    }
}

fn require_active_person(db: &Db, person_id: &str) -> Result<(), FormError> {
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
        params![person_id, ACTIVE_STATE],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(FormError::SignerPersonUnknown)
    }
}

pub(crate) fn write_signed_form_row(
    db: &Db,
    request: &CommandRequest,
    filing: &FormFiling,
    command_id: &Command,
) -> Result<FiledForm, FormError> {
    let subject = active_patient_subject(db, filing.patient_id)?;
    let filed_from = filing.filed_from.trim();
    if filed_from.is_empty() {
        return Err(FormError::FiledFromBlank);
    }
    let signer_name = filing.signer_name.trim();
    if signer_name.is_empty() {
        return Err(FormError::SignerNameBlank);
    }
    if let Some(person_id) = filing.signer_person_id {
        require_active_person(db, person_id)?;
    }
    let today = local_time::local_today(db, &subject.home_office_id)?;
    if filing.signed_on > today {
        return Err(FormError::SignedOnInFuture);
    }
    let registered = documents::append_registered_document(
        db,
        &NewDocument {
            chart_id: &subject.chart_id,
            relative_path: filing.relative_path,
            kind: DocumentKind::Form,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: Some(filing.signed_on),
        },
        command_id,
    )?;
    let document_id = registered.document_id;
    let form_signature_id = new_ulid(db)?;
    let filed_at = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO form_signature ( \
            id, position, patient_id, form_type, status, document_id, signer_name, \
            signer_person_id, refusal_reason, refusal_note, signed_on, filed_at, \
            filed_by, filed_from, command_id \
         ) VALUES ( \
            ?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM form_signature), \
            ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, ?8, ?9, ?10, ?11, ?12 \
         )",
        params![
            form_signature_id,
            filing.patient_id,
            filing.form_type.as_str(),
            ON_FILE_STATUS,
            document_id,
            signer_name,
            filing.signer_person_id,
            date_text(filing.signed_on),
            filed_at,
            request.user_id,
            filed_from,
            command_id.id(),
        ],
    )?;
    Ok(FiledForm {
        form_signature_id,
        document_id,
    })
}

fn write_signed_form(
    db: &Db,
    request: &CommandRequest,
    filing: &FormFiling,
    command_id: &Command,
) -> Result<String, FormError> {
    let filed = write_signed_form_row(db, request, filing, command_id)?;
    commands::audit_success(
        db,
        request,
        FILE_SIGNED_FORM,
        FORM_SIGNATURE_TABLE,
        &filed.form_signature_id,
        Some(filing.patient_id),
        command_id,
    )?;
    Ok(filed.form_signature_id)
}

fn write_hipaa_refusal(
    db: &Db,
    request: &CommandRequest,
    refusal: &HipaaRefusal,
    command_id: &Command,
) -> Result<String, FormError> {
    let subject = active_patient_subject(db, refusal.patient_id)?;
    let filed_from = refusal.filed_from.trim();
    if filed_from.is_empty() {
        return Err(FormError::FiledFromBlank);
    }
    let today = local_time::local_today(db, &subject.home_office_id)?;
    if refusal.signed_on > today {
        return Err(FormError::SignedOnInFuture);
    }
    let note = refusal.note.map(str::trim).filter(|text| !text.is_empty());
    let form_signature_id = new_ulid(db)?;
    let filed_at = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO form_signature ( \
            id, position, patient_id, form_type, status, document_id, signer_name, \
            signer_person_id, refusal_reason, refusal_note, signed_on, filed_at, \
            filed_by, filed_from, command_id \
         ) VALUES ( \
            ?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM form_signature), \
            ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6, ?7, ?8, ?9, ?10, ?11 \
         )",
        params![
            form_signature_id,
            refusal.patient_id,
            FormType::HipaaAcknowledgment.as_str(),
            DECLINED_STATUS,
            refusal.reason.as_str(),
            note,
            date_text(refusal.signed_on),
            filed_at,
            request.user_id,
            filed_from,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_HIPAA_REFUSAL,
        FORM_SIGNATURE_TABLE,
        &form_signature_id,
        Some(refusal.patient_id),
        command_id,
    )?;
    Ok(form_signature_id)
}

fn load_patient_forms(db: &Db, patient_id: &str) -> Result<PatientForms, FormError> {
    require_patient_exists(db, patient_id)?;
    let patients = crate::patient_merge::merged_patient_ids_expr("form_signature.patient_id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT form_signature.id, form_signature.form_type, form_signature.status, \
                form_signature.document_id, form_signature.signer_name, \
                form_signature.signer_person_id, form_signature.refusal_reason, \
                form_signature.refusal_note, form_signature.signed_on, \
                form_signature.filed_at, author.name, form_signature.filed_from \
         FROM form_signature \
         JOIN user author ON author.id = form_signature.filed_by \
         LEFT JOIN document ON document.id = form_signature.document_id \
         WHERE {patients} \
           AND (form_signature.status = ?2 \
                OR (form_signature.status = ?3 AND document.status = ?4)) \
         ORDER BY form_signature.filed_at DESC, form_signature.position DESC"
    ))?;
    let rows = statement
        .query_map(
            params![
                patient_id,
                DECLINED_STATUS,
                ON_FILE_STATUS,
                documents::REGISTERED_STATUS,
            ],
            |row| {
                let form_type_text: String = row.get(1)?;
                let form_type = FormType::from_stored(&form_type_text).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(
                        1,
                        "form_type".into(),
                        rusqlite::types::Type::Text,
                    )
                })?;
                let signed_on: SqlDate = row.get(8)?;
                let filed_at: SqlInstant = row.get(9)?;
                Ok(StoredFormRow {
                    id: row.get(0)?,
                    form_type,
                    status: row.get(2)?,
                    document_id: row.get(3)?,
                    signer_name: row.get(4)?,
                    signer_person_id: row.get(5)?,
                    refusal_reason: row.get(6)?,
                    refusal_note: row.get(7)?,
                    signed_on: signed_on.0,
                    filed_at: filed_at.0,
                    filed_by: row.get(10)?,
                    filed_from: row.get(11)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut forms = Vec::with_capacity(FormType::ALL.len());
    let mut missing_count: u8 = 0;
    for form_type in FormType::ALL {
        let latest = rows.iter().find(|row| row.form_type == form_type);
        let status = match latest {
            Some(row) => stored_to_status(row)?,
            None => {
                missing_count += 1;
                FormStatus::Missing
            }
        };
        forms.push(FormSummary { form_type, status });
    }
    Ok(PatientForms {
        forms,
        missing_count,
    })
}

fn stored_to_status(row: &StoredFormRow) -> rusqlite::Result<FormStatus> {
    if row.status == DECLINED_STATUS {
        let reason_text = row.refusal_reason.as_deref().unwrap_or("");
        let refusal_reason = HipaaRefusalReason::from_stored(reason_text).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(
                6,
                "refusal_reason".into(),
                rusqlite::types::Type::Text,
            )
        })?;
        return Ok(FormStatus::Declined {
            form_signature_id: row.id.clone(),
            refusal_reason,
            refusal_note: row.refusal_note.clone(),
            signed_on: row.signed_on,
            filed_at: row.filed_at,
            filed_by: row.filed_by.clone(),
            filed_from: row.filed_from.clone(),
        });
    }
    let document_id = row.document_id.clone().ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(3, "document_id".into(), rusqlite::types::Type::Null)
    })?;
    let signer_name = row.signer_name.clone().ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(4, "signer_name".into(), rusqlite::types::Type::Null)
    })?;
    Ok(FormStatus::OnFile {
        form_signature_id: row.id.clone(),
        document_id,
        signed_on: row.signed_on,
        signer_name,
        signer_person_id: row.signer_person_id.clone(),
        filed_at: row.filed_at,
        filed_by: row.filed_by.clone(),
        filed_from: row.filed_from.clone(),
    })
}

fn checked_form_file(
    db: &Db,
    patient_id: &str,
    form_signature_id: &str,
) -> Result<DocumentFile, FormError> {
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
                ON_FILE_STATUS,
                DocumentKind::Form.as_str(),
                documents::REGISTERED_STATUS,
            ],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(FormError::UnknownForm)?;
    documents::checked_file(db, &document_id).map_err(FormError::from)
}
