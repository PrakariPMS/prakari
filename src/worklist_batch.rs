use std::collections::BTreeSet;

use prakari_rules::patient_record_lifecycle::PatientRecordState;
use prakari_rules::task_lifecycle::TaskPriority;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::commands::{self, CommandError, CommandRequest, ReadOutcome, Reader};
use crate::dates::{SqlDate, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::messaging::{
    self, MessagingChannel, MessagingError, MessagingPurpose, NewPatientMessage,
};
use crate::outreach::{self, ContactOutcome, ContactPurpose};
use crate::permissions::{self, Access, Permission};
use crate::reports::catalog;
use crate::reports::model::{Cell, Report, ReportError};
use crate::saved_worklists::{self, SavedWorklist, SavedWorklistFilters, SortDir};
use crate::sha256::sha256_hex;
use crate::tasks::{self, NewStaffTask, TaskEntityKind};

pub const DEFAULT_MAX_BATCH_SIZE: usize = 50;
pub const MAX_ALLOWED_BATCH_SIZE: usize = 500;

const PREVIEW_WORKLIST_BATCH: &str = "preview_worklist_batch";
const EXECUTE_WORKLIST_BATCH: &str = "execute_worklist_batch";
const SET_WORKLIST_BATCH_POLICY: &str = "set_worklist_batch_policy";
const WORKLIST_BATCH_POLICY_TABLE: &str = "worklist_batch_policy";
const PATIENT_TABLE: &str = "patient";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorklistBatchTarget {
    Saved {
        worklist_id: String,
    },
    BuiltIn {
        report_name: String,
        filters: Box<SavedWorklistFilters>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchActionSpec {
    RecordOutreach {
        purpose: ContactPurpose,
        outcome: ContactOutcome,
    },
    QueueMessage {
        channel: MessagingChannel,
        purpose: MessagingPurpose,
        payload: String,
    },
    CreateStaffTask {
        title: String,
        notes: Option<String>,
        priority: TaskPriority,
        assigned_user_id: Option<String>,
        assigned_role_id: Option<String>,
        due_on: Option<SqlDate>,
        office_id: Option<String>,
    },
}

impl BatchActionSpec {
    pub fn kind_str(&self) -> &'static str {
        match self {
            BatchActionSpec::RecordOutreach { .. } => "record_outreach",
            BatchActionSpec::QueueMessage { .. } => "queue_message",
            BatchActionSpec::CreateStaffTask { .. } => "create_staff_task",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchSkipReason {
    MissingPatient,
    DuplicatePatient,
    Deceased,
    OutreachStop,
    ConsentRevoked,
    NoConsent,
    MissingContactPoint,
    ChannelPreference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchPreviewRow {
    pub row_key: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub office_id: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchSkippedRow {
    pub row_key: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub reason: BatchSkipReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorklistBatchPreview {
    pub source_title: String,
    pub action_kind: String,
    pub preview_hash: String,
    pub max_batch_size: usize,
    pub exceeds_cap: bool,
    pub total_matched: usize,
    pub eligible_count: usize,
    pub skipped_outreach_stop: usize,
    pub skipped_consent: usize,
    pub skipped_missing_contact: usize,
    pub skipped_other: usize,
    pub eligible: Vec<BatchPreviewRow>,
    pub skipped: Vec<BatchSkippedRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorklistBatchResult {
    pub batch_run_id: String,
    pub action_kind: String,
    pub preview_hash: String,
    pub succeeded: usize,
    pub skipped_consent: usize,
    pub skipped_outreach_stop: usize,
    pub skipped_missing_contact: usize,
    pub skipped_other: usize,
    pub failed: usize,
    pub created_ids: Vec<String>,
    pub skipped: Vec<BatchSkippedRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorklistBatchPolicy {
    pub max_batch_size: usize,
}

#[derive(Debug, Clone)]
pub struct WorklistBatchPreviewRequest {
    pub target: WorklistBatchTarget,
    pub action: BatchActionSpec,
}

#[derive(Debug, Clone)]
pub struct WorklistBatchExecuteRequest {
    pub target: WorklistBatchTarget,
    pub action: BatchActionSpec,
    pub preview_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorklistBatchRefusal {
    InvalidMaxBatchSize,
    EmptyMessagePayload,
    BlankTaskTitle,
    BlankPreviewHash,
    PreviewHashMismatch,
    ExceedsBatchCap {
        eligible: usize,
        max_batch_size: usize,
    },
    EmptyEligibleBatch,
    UnknownSourceReport(String),
    UnknownWorklist,
    UnsupportedFilter(String),
    MissingOffice,
    ActionFailed(String),
}

#[derive(Debug)]
pub enum WorklistBatchError {
    Refused(WorklistBatchRefusal),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for WorklistBatchError {
    fn from(failure: rusqlite::Error) -> Self {
        WorklistBatchError::Database(failure)
    }
}

impl From<WorklistBatchError> for CommandError {
    fn from(failure: WorklistBatchError) -> Self {
        match failure {
            WorklistBatchError::Database(inner) => CommandError::Database(inner),
            other => CommandError::WorklistBatch(other),
        }
    }
}

pub fn worklist_batch_policy(
    db: &Db,
    reader: &Reader,
) -> Result<WorklistBatchPolicy, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    load_policy(db).map_err(CommandError::Database)
}

pub fn set_worklist_batch_policy(
    db: &Db,
    request: &CommandRequest,
    max_batch_size: usize,
) -> Result<WorklistBatchPolicy, CommandError> {
    if max_batch_size == 0 || max_batch_size > MAX_ALLOWED_BATCH_SIZE {
        return Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::InvalidMaxBatchSize,
        )));
    }
    commands::run_refusable_practice_wide(
        db,
        SET_WORKLIST_BATCH_POLICY,
        request,
        Permission::SetupOffice,
        None,
        |db, command| {
            let practice_id = local_time::the_practice_id(db)
                .map_err(|_| WorklistBatchError::Refused(WorklistBatchRefusal::MissingOffice))?;
            let now = instant_text(db.clock().now().naive_utc());
            db.conn().execute(
                "INSERT INTO worklist_batch_policy (practice_id, max_batch_size, updated_at, updated_by, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(practice_id) DO UPDATE SET \
                   max_batch_size = excluded.max_batch_size, \
                   updated_at = excluded.updated_at, \
                   updated_by = excluded.updated_by, \
                   command_id = excluded.command_id",
                params![
                    practice_id,
                    max_batch_size as i64,
                    now,
                    command.user_id(),
                    command.id(),
                ],
            )?;
            Ok::<String, WorklistBatchError>(WORKLIST_BATCH_POLICY_TABLE.to_string())
        },
    )?;
    load_policy(db).map_err(CommandError::Database)
}

pub enum PendingWorklistBatchPreview {
    Denied {
        user_id: String,
        permission: Permission,
    },
    Ready {
        user_id: String,
        preview: WorklistBatchPreview,
    },
}

impl PendingWorklistBatchPreview {
    pub fn finish(self, db: &Db) -> Result<WorklistBatchPreview, CommandError> {
        match self {
            PendingWorklistBatchPreview::Denied {
                user_id,
                permission,
            } => {
                db.in_transaction(|db| {
                    commands::audit_read(
                        db,
                        &user_id,
                        PREVIEW_WORKLIST_BATCH,
                        "query",
                        PREVIEW_WORKLIST_BATCH,
                        None,
                        ReadOutcome::Denied(permission),
                    )
                })?;
                Err(CommandError::Forbidden { permission })
            }
            PendingWorklistBatchPreview::Ready { user_id, preview } => {
                db.in_transaction(|db| {
                    commands::audit_read(
                        db,
                        &user_id,
                        PREVIEW_WORKLIST_BATCH,
                        "query",
                        PREVIEW_WORKLIST_BATCH,
                        None,
                        ReadOutcome::Success,
                    )?;
                    let mut audited_patients = BTreeSet::new();
                    for row in preview.eligible.iter().map(|row| row.patient_id.as_deref()) {
                        if let Some(patient_id) = row
                            && audited_patients.insert(patient_id)
                        {
                            commands::audit_read_once(
                                db,
                                &user_id,
                                PREVIEW_WORKLIST_BATCH,
                                PATIENT_TABLE,
                                patient_id,
                                patient_id,
                            )?;
                        }
                    }
                    for row in preview.skipped.iter().map(|row| row.patient_id.as_deref()) {
                        if let Some(patient_id) = row
                            && audited_patients.insert(patient_id)
                        {
                            commands::audit_read_once(
                                db,
                                &user_id,
                                PREVIEW_WORKLIST_BATCH,
                                PATIENT_TABLE,
                                patient_id,
                                patient_id,
                            )?;
                        }
                    }
                    Ok::<(), rusqlite::Error>(())
                })?;
                Ok(preview)
            }
        }
    }
}

pub fn preview_worklist_batch_for_audit(
    db: &Db,
    reader: &Reader,
    input: &WorklistBatchPreviewRequest,
) -> Result<PendingWorklistBatchPreview, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    if let Some(permission) = missing_batch_read_permission(db, reader)? {
        return Ok(PendingWorklistBatchPreview::Denied {
            user_id: reader.user_id.to_string(),
            permission,
        });
    }
    validate_action_spec(&input.action)?;
    match db.in_transaction(|db| evaluate_batch(db, reader, &input.target, &input.action, false)) {
        Ok(evaluated) => Ok(PendingWorklistBatchPreview::Ready {
            user_id: reader.user_id.to_string(),
            preview: evaluated.preview,
        }),
        Err(CommandError::Forbidden { permission }) => Ok(PendingWorklistBatchPreview::Denied {
            user_id: reader.user_id.to_string(),
            permission,
        }),
        Err(other) => Err(other),
    }
}

pub fn preview_worklist_batch(
    db: &Db,
    reader: &Reader,
    input: &WorklistBatchPreviewRequest,
) -> Result<WorklistBatchPreview, CommandError> {
    preview_worklist_batch_for_audit(db, reader, input)?.finish(db)
}

pub fn execute_worklist_batch(
    db: &Db,
    request: &CommandRequest,
    input: &WorklistBatchExecuteRequest,
) -> Result<WorklistBatchResult, CommandError> {
    validate_action_spec(&input.action)?;
    if input.preview_hash.trim().is_empty() {
        return Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::BlankPreviewHash,
        )));
    }

    let accesses = [
        Access {
            permission: Permission::PatientEdit,
            office_id: None,
        },
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        Access {
            permission: Permission::PatientView,
            office_id: None,
        },
    ];

    let batch_run_id = commands::run_refusable_all(
        db,
        EXECUTE_WORKLIST_BATCH,
        request,
        &accesses,
        None,
        |db, command| {
            let reader = Reader {
                user_id: command.user_id(),
            };
            let evaluated = evaluate_batch(db, &reader, &input.target, &input.action, true)
                .map_err(batch_error_from_command)?;
            if evaluated.preview.exceeds_cap {
                return Err(WorklistBatchError::Refused(
                    WorklistBatchRefusal::ExceedsBatchCap {
                        eligible: evaluated.preview.eligible_count,
                        max_batch_size: evaluated.preview.max_batch_size,
                    },
                ));
            }
            if evaluated.preview.preview_hash != input.preview_hash.trim() {
                return Err(WorklistBatchError::Refused(
                    WorklistBatchRefusal::PreviewHashMismatch,
                ));
            }
            if evaluated.items.is_empty() {
                return Err(WorklistBatchError::Refused(
                    WorklistBatchRefusal::EmptyEligibleBatch,
                ));
            }

            let mut created_ids = Vec::with_capacity(evaluated.items.len());
            for item in &evaluated.items {
                let created_id = execute_item(db, request, command, item, &input.action)?;
                created_ids.push(created_id);
            }

            let batch_run_id = new_ulid(db)?;
            let result = WorklistBatchResult {
                batch_run_id: batch_run_id.clone(),
                action_kind: input.action.kind_str().to_string(),
                preview_hash: evaluated.preview.preview_hash.clone(),
                succeeded: created_ids.len(),
                skipped_consent: evaluated.preview.skipped_consent,
                skipped_outreach_stop: evaluated.preview.skipped_outreach_stop,
                skipped_missing_contact: evaluated.preview.skipped_missing_contact,
                skipped_other: evaluated.preview.skipped_other,
                failed: 0,
                created_ids,
                skipped: evaluated.preview.skipped,
            };
            let summary_json = serde_json::to_string(&result).map_err(|failure| {
                WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(failure.to_string()))
            })?;
            let practice_id = local_time::the_practice_id(db)
                .map_err(|_| WorklistBatchError::Refused(WorklistBatchRefusal::MissingOffice))?;
            let now = instant_text(db.clock().now().naive_utc());
            db.conn().execute(
                "INSERT INTO worklist_batch_run \
                 (id, practice_id, action_kind, preview_hash, summary_json, executed_by, executed_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    batch_run_id,
                    practice_id,
                    result.action_kind,
                    result.preview_hash,
                    summary_json,
                    command.user_id(),
                    now,
                    command.id(),
                ],
            )?;
            Ok::<String, WorklistBatchError>(batch_run_id)
        },
    )?;

    load_batch_run(db, &batch_run_id)
}

struct EvaluatedItem {
    row_key: String,
    patient_id: Option<String>,
    person_id: Option<String>,
    office_id: Option<String>,
}

struct EvaluatedBatch {
    preview: WorklistBatchPreview,
    items: Vec<EvaluatedItem>,
}

fn evaluate_batch(
    db: &Db,
    reader: &Reader,
    target: &WorklistBatchTarget,
    action: &BatchActionSpec,
    audit_denied: bool,
) -> Result<EvaluatedBatch, CommandError> {
    let (target_key, report) = load_target_report(db, reader, target, audit_denied)?;
    let policy = load_policy(db)?;
    let default_office = resolve_default_office(db, reader.user_id, action)?;

    let mut eligible = Vec::new();
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    let mut seen_patients = BTreeSet::new();
    let mut skipped_outreach_stop = 0usize;
    let mut skipped_consent = 0usize;
    let mut skipped_missing_contact = 0usize;
    let mut skipped_other = 0usize;

    let total_matched = report.rows.len();
    for row in &report.rows {
        let summary = row_summary(&report, row);
        match action {
            BatchActionSpec::RecordOutreach { purpose, .. } => {
                let Some(patient_id) = row.patient_id.as_deref() else {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: None,
                        patient_name: None,
                        reason: BatchSkipReason::MissingPatient,
                        detail: "Row is not linked to a patient.".to_string(),
                    });
                    continue;
                };
                if seen_patients.contains(patient_id) {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: Some(patient_id.to_string()),
                        patient_name: patient_display_name(db, patient_id)?,
                        reason: BatchSkipReason::DuplicatePatient,
                        detail: "Patient already included in this batch.".to_string(),
                    });
                    continue;
                }
                seen_patients.extend([patient_id.to_string()]);
                match outreach::active_subject(db, patient_id) {
                    Ok(subject) => {
                        if let Some(deceased_on) = subject.deceased_on {
                            skipped_other += 1;
                            skipped.push(BatchSkippedRow {
                                row_key: row.key.clone(),
                                patient_id: Some(patient_id.to_string()),
                                patient_name: Some(subject.name),
                                reason: BatchSkipReason::Deceased,
                                detail: format!("Patient marked deceased on {deceased_on}."),
                            });
                            continue;
                        }
                        if let Some(reason) = subject
                            .stop
                            .filter(|stop| stop.refuses_contact_about(*purpose))
                        {
                            skipped_outreach_stop += 1;
                            skipped.push(BatchSkippedRow {
                                row_key: row.key.clone(),
                                patient_id: Some(patient_id.to_string()),
                                patient_name: Some(subject.name),
                                reason: BatchSkipReason::OutreachStop,
                                detail: format!("Outreach stop active ({}).", reason.as_str()),
                            });
                            continue;
                        }
                        eligible.push(BatchPreviewRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(subject.name),
                            office_id: Some(subject.home_office_id.clone()),
                            summary,
                        });
                        items.push(EvaluatedItem {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            person_id: None,
                            office_id: Some(subject.home_office_id),
                        });
                    }
                    Err(_) => {
                        skipped_other += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: None,
                            reason: BatchSkipReason::MissingPatient,
                            detail: "Patient record is not active.".to_string(),
                        });
                    }
                }
            }
            BatchActionSpec::QueueMessage {
                channel, purpose, ..
            } => {
                let Some(patient_id) = row.patient_id.as_deref() else {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: None,
                        patient_name: None,
                        reason: BatchSkipReason::MissingPatient,
                        detail: "Row is not linked to a patient.".to_string(),
                    });
                    continue;
                };
                if seen_patients.contains(patient_id) {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: Some(patient_id.to_string()),
                        patient_name: patient_display_name(db, patient_id)?,
                        reason: BatchSkipReason::DuplicatePatient,
                        detail: "Patient already included in this batch.".to_string(),
                    });
                    continue;
                }
                seen_patients.extend([patient_id.to_string()]);
                let Some(info) = load_patient_contact_info(db, patient_id)? else {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: Some(patient_id.to_string()),
                        patient_name: None,
                        reason: BatchSkipReason::MissingPatient,
                        detail: "Patient record is not active.".to_string(),
                    });
                    continue;
                };
                match messaging::check_message_allowed(db, &info.person_id, *channel, *purpose) {
                    Ok(()) => {}
                    Err(MessagingError::OutreachStopped { reason }) => {
                        skipped_outreach_stop += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::OutreachStop,
                            detail: format!("Outreach stop active ({}).", reason.as_str()),
                        });
                        continue;
                    }
                    Err(MessagingError::ConsentRevoked { .. }) => {
                        skipped_consent += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::ConsentRevoked,
                            detail: "Messaging consent was revoked.".to_string(),
                        });
                        continue;
                    }
                    Err(MessagingError::MarketingOptedOut { .. }) => {
                        skipped_consent += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::ConsentRevoked,
                            detail: "Patient opted out of marketing.".to_string(),
                        });
                        continue;
                    }
                    Err(MessagingError::NoConsent { .. }) => {
                        skipped_consent += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::NoConsent,
                            detail: "No messaging consent on file for this channel and purpose."
                                .to_string(),
                        });
                        continue;
                    }
                    Err(MessagingError::ChannelNotPermitted { preferred }) => {
                        skipped_consent += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::ChannelPreference,
                            detail: format!(
                                "Patient prefers {} communication.",
                                preferred.as_str()
                            ),
                        });
                        continue;
                    }
                    Err(MessagingError::PersonDeceased { deceased_on }) => {
                        skipped_other += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::Deceased,
                            detail: format!("Patient marked deceased on {deceased_on}."),
                        });
                        continue;
                    }
                    Err(_) => {
                        skipped_other += 1;
                        skipped.push(BatchSkippedRow {
                            row_key: row.key.clone(),
                            patient_id: Some(patient_id.to_string()),
                            patient_name: Some(info.name),
                            reason: BatchSkipReason::MissingPatient,
                            detail: "Patient is not eligible for messaging.".to_string(),
                        });
                        continue;
                    }
                }
                if !has_active_contact_point(db, &info.person_id, *channel)? {
                    skipped_missing_contact += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: Some(patient_id.to_string()),
                        patient_name: Some(info.name),
                        reason: BatchSkipReason::MissingContactPoint,
                        detail: format!("No active {} contact point on file.", channel.as_str()),
                    });
                    continue;
                }
                eligible.push(BatchPreviewRow {
                    row_key: row.key.clone(),
                    patient_id: Some(patient_id.to_string()),
                    patient_name: Some(info.name),
                    office_id: Some(info.home_office_id.clone()),
                    summary,
                });
                items.push(EvaluatedItem {
                    row_key: row.key.clone(),
                    patient_id: Some(patient_id.to_string()),
                    person_id: Some(info.person_id),
                    office_id: Some(info.home_office_id),
                });
            }
            BatchActionSpec::CreateStaffTask { office_id, .. } => {
                let (patient_name, target_office) = match row.patient_id.as_deref() {
                    Some(pid) => match load_patient_contact_info(db, pid)? {
                        Some(info) => (
                            Some(info.name),
                            office_id.clone().or(Some(info.home_office_id)),
                        ),
                        None => (None, office_id.clone().or_else(|| default_office.clone())),
                    },
                    None => (None, office_id.clone().or_else(|| default_office.clone())),
                };
                if target_office.is_none() {
                    skipped_other += 1;
                    skipped.push(BatchSkippedRow {
                        row_key: row.key.clone(),
                        patient_id: row.patient_id.clone(),
                        patient_name,
                        reason: BatchSkipReason::MissingPatient,
                        detail: "No office could be resolved for this task.".to_string(),
                    });
                    continue;
                }
                eligible.push(BatchPreviewRow {
                    row_key: row.key.clone(),
                    patient_id: row.patient_id.clone(),
                    patient_name,
                    office_id: target_office.clone(),
                    summary,
                });
                items.push(EvaluatedItem {
                    row_key: row.key.clone(),
                    patient_id: row.patient_id.clone(),
                    person_id: None,
                    office_id: target_office,
                });
            }
        }
    }

    let preview_hash = compute_preview_hash(&target_key, action, &items);
    let eligible_count = eligible.len();
    let exceeds_cap = eligible_count > policy.max_batch_size;

    Ok(EvaluatedBatch {
        preview: WorklistBatchPreview {
            source_title: report.title,
            action_kind: action.kind_str().to_string(),
            preview_hash,
            max_batch_size: policy.max_batch_size,
            exceeds_cap,
            total_matched,
            eligible_count,
            skipped_outreach_stop,
            skipped_consent,
            skipped_missing_contact,
            skipped_other,
            eligible,
            skipped,
        },
        items,
    })
}

fn execute_item(
    db: &Db,
    request: &CommandRequest,
    command: &commands::Command,
    item: &EvaluatedItem,
    action: &BatchActionSpec,
) -> Result<String, WorklistBatchError> {
    match action {
        BatchActionSpec::RecordOutreach { purpose, outcome } => {
            let patient_id = item.patient_id.as_deref().ok_or_else(|| {
                WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(
                    "Missing patient id for outreach.".to_string(),
                ))
            })?;
            outreach::write_contact(db, request, patient_id, *purpose, *outcome, command.id())
                .map_err(|err| {
                    WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(format!(
                        "{err:?}"
                    )))
                })
        }
        BatchActionSpec::QueueMessage {
            channel,
            purpose,
            payload,
        } => {
            let person_id = item.person_id.as_deref().ok_or_else(|| {
                WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(
                    "Missing person id for message.".to_string(),
                ))
            })?;
            messaging::write_patient_message(
                db,
                request,
                &NewPatientMessage {
                    person_id,
                    channel: *channel,
                    purpose: *purpose,
                    payload,
                },
                command.id(),
            )
            .map_err(|err| {
                WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(format!("{err:?}")))
            })
        }
        BatchActionSpec::CreateStaffTask {
            title,
            notes,
            priority,
            assigned_user_id,
            assigned_role_id,
            due_on,
            ..
        } => {
            let office_id = item
                .office_id
                .as_deref()
                .ok_or(WorklistBatchError::Refused(
                    WorklistBatchRefusal::MissingOffice,
                ))?;
            let (entity_kind, entity_id) = match item.patient_id.as_deref() {
                Some(pid) => (TaskEntityKind::Patient, Some(pid)),
                None => (TaskEntityKind::None, None),
            };
            tasks::create_task_tx(
                db,
                request,
                &NewStaffTask {
                    office_id,
                    patient_id: item.patient_id.as_deref(),
                    entity_kind,
                    entity_id,
                    title: title.trim(),
                    notes: notes.as_deref(),
                    priority: *priority,
                    assigned_user_id: assigned_user_id.as_deref(),
                    assigned_role_id: assigned_role_id.as_deref(),
                    due_on: *due_on,
                },
                command,
            )
            .map_err(|err| {
                WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(format!("{err:?}")))
            })
        }
    }
}

fn load_target_report(
    db: &Db,
    reader: &Reader,
    target: &WorklistBatchTarget,
    audit_denied: bool,
) -> Result<(String, Report), CommandError> {
    match target {
        WorklistBatchTarget::Saved { worklist_id } => {
            let worklist = saved_worklists::load_readable_worklist(db, reader.user_id, worklist_id)
                .map_err(|_| {
                    CommandError::WorklistBatch(WorklistBatchError::Refused(
                        WorklistBatchRefusal::UnknownWorklist,
                    ))
                })?;
            let def = catalog::find_report(&worklist.source_report).ok_or_else(|| {
                CommandError::WorklistBatch(WorklistBatchError::Refused(
                    WorklistBatchRefusal::UnknownSourceReport(worklist.source_report.clone()),
                ))
            })?;
            require_source_permission(db, reader, def.permission, audit_denied)?;
            let req = saved_worklists::build_report_request(def, &worklist.filters, None)?;
            let raw = catalog::run_in_tx(db, reader, def, &req).map_err(map_report_err)?;
            let shaped = saved_worklists::shape_report(raw, &worklist);
            Ok((format!("saved:{}", worklist.id), shaped))
        }
        WorklistBatchTarget::BuiltIn {
            report_name,
            filters,
        } => {
            let def = catalog::find_report(report_name.trim()).ok_or_else(|| {
                CommandError::WorklistBatch(WorklistBatchError::Refused(
                    WorklistBatchRefusal::UnknownSourceReport(report_name.clone()),
                ))
            })?;
            require_source_permission(db, reader, def.permission, audit_denied)?;
            let req = saved_worklists::build_report_request(def, filters, None)?;
            let raw = catalog::run_in_tx(db, reader, def, &req).map_err(map_report_err)?;
            let synthetic = SavedWorklist {
                id: String::new(),
                name: raw.title.clone(),
                source_report: def.name.to_string(),
                source_title: def.title.to_string(),
                filters: filters.as_ref().clone(),
                columns: Vec::new(),
                sort_column: None,
                sort_dir: SortDir::Asc,
                shared: false,
                created_by: reader.user_id.to_string(),
                created_by_name: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
                retired: false,
            };
            let shaped = saved_worklists::shape_report(raw, &synthetic);
            Ok((format!("report:{}", def.name), shaped))
        }
    }
}

fn missing_batch_read_permission(db: &Db, reader: &Reader) -> rusqlite::Result<Option<Permission>> {
    let held: Vec<Permission> = permissions::held_at_any_office(db, reader.user_id)?
        .into_iter()
        .collect();
    for permission in [
        Permission::ScheduleView,
        Permission::PatientView,
        Permission::PatientEdit,
    ] {
        if !permissions::satisfied_by(permission, &held) {
            return Ok(Some(permission));
        }
    }
    Ok(None)
}

fn require_source_permission(
    db: &Db,
    reader: &Reader,
    permission: Permission,
    audit_denied: bool,
) -> Result<(), CommandError> {
    let held: Vec<Permission> = permissions::held_at_any_office(db, reader.user_id)?
        .into_iter()
        .collect();
    if !permissions::satisfied_by(permission, &held) {
        if audit_denied {
            commands::audit_read(
                db,
                reader.user_id,
                PREVIEW_WORKLIST_BATCH,
                "query",
                PREVIEW_WORKLIST_BATCH,
                None,
                ReadOutcome::Denied(permission),
            )?;
        }
        return Err(CommandError::Forbidden { permission });
    }
    Ok(())
}

fn validate_action_spec(action: &BatchActionSpec) -> Result<(), CommandError> {
    match action {
        BatchActionSpec::RecordOutreach { .. } => Ok(()),
        BatchActionSpec::QueueMessage { payload, .. } => {
            if payload.trim().is_empty() {
                return Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
                    WorklistBatchRefusal::EmptyMessagePayload,
                )));
            }
            Ok(())
        }
        BatchActionSpec::CreateStaffTask { title, .. } => {
            if title.trim().is_empty() {
                return Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
                    WorklistBatchRefusal::BlankTaskTitle,
                )));
            }
            Ok(())
        }
    }
}

fn load_policy(db: &Db) -> rusqlite::Result<WorklistBatchPolicy> {
    let stored: Option<i64> = db
        .conn()
        .query_row(
            "SELECT max_batch_size FROM worklist_batch_policy LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(WorklistBatchPolicy {
        max_batch_size: stored
            .map(|value| value as usize)
            .unwrap_or(DEFAULT_MAX_BATCH_SIZE),
    })
}

fn load_batch_run(db: &Db, batch_run_id: &str) -> Result<WorklistBatchResult, CommandError> {
    let raw: String = db.conn().query_row(
        "SELECT summary_json FROM worklist_batch_run WHERE id = ?1",
        [batch_run_id],
        |row| row.get(0),
    )?;
    serde_json::from_str(&raw).map_err(|failure| {
        CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::ActionFailed(failure.to_string()),
        ))
    })
}

fn resolve_default_office(
    db: &Db,
    user_id: &str,
    action: &BatchActionSpec,
) -> rusqlite::Result<Option<String>> {
    if let BatchActionSpec::CreateStaffTask {
        office_id: Some(oid),
        ..
    } = action
    {
        return Ok(Some(oid.clone()));
    }
    let offices = permissions::offices_permitting(db, user_id, Permission::PatientEdit)?;
    Ok(offices.into_iter().next())
}

struct PatientContactInfo {
    person_id: String,
    name: String,
    home_office_id: String,
}

fn load_patient_contact_info(
    db: &Db,
    patient_id: &str,
) -> rusqlite::Result<Option<PatientContactInfo>> {
    db.conn()
        .query_row(
            "SELECT patient.person_id, person.last_name || ', ' || person.first_name, patient.home_office_id \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1 AND patient.record_state = ?2",
            params![patient_id, PatientRecordState::Active.as_str()],
            |row| {
                Ok(PatientContactInfo {
                    person_id: row.get(0)?,
                    name: row.get(1)?,
                    home_office_id: row.get(2)?,
                })
            },
        )
        .optional()
}

fn patient_display_name(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT person.last_name || ', ' || person.first_name \
             FROM patient JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn has_active_contact_point(
    db: &Db,
    person_id: &str,
    channel: MessagingChannel,
) -> rusqlite::Result<bool> {
    match channel {
        MessagingChannel::Sms | MessagingChannel::Phone => db.conn().query_row(
            "SELECT (SELECT mobile_phone IS NOT NULL AND trim(mobile_phone) <> '' FROM person WHERE id = ?1) \
             OR EXISTS( \
               SELECT 1 FROM contact_point \
               WHERE person_id = ?1 AND kind = 'phone' AND effective_to IS NULL \
             )",
            [person_id],
            |row| row.get(0),
        ),
        MessagingChannel::Email => db.conn().query_row(
            "SELECT (SELECT email IS NOT NULL AND trim(email) <> '' FROM person WHERE id = ?1) \
             OR EXISTS( \
               SELECT 1 FROM contact_point \
               WHERE person_id = ?1 AND kind = 'email' AND effective_to IS NULL \
             )",
            [person_id],
            |row| row.get(0),
        ),
    }
}

fn row_summary(report: &Report, row: &crate::reports::model::Row) -> String {
    let parts: Vec<String> = report
        .columns
        .iter()
        .zip(row.cells.iter())
        .take(3)
        .filter_map(|(col, cell)| match cell {
            Cell::Empty => None,
            Cell::Text(text) if !text.is_empty() => Some(format!("{}: {text}", col.label)),
            Cell::Number(value) => Some(format!("{}: {value}", col.label)),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        row.key.clone()
    } else {
        parts.join(" · ")
    }
}

fn compute_preview_hash(
    target_key: &str,
    action: &BatchActionSpec,
    items: &[EvaluatedItem],
) -> String {
    let mut canonical = String::new();
    canonical.push_str(target_key);
    canonical.push('\n');
    canonical.push_str(action.kind_str());
    canonical.push('\n');
    match action {
        BatchActionSpec::RecordOutreach { purpose, outcome } => {
            canonical.push_str(match purpose {
                ContactPurpose::Recall => "recall",
                ContactPurpose::Treatment => "treatment",
                ContactPurpose::Reactivation => "reactivation",
            });
            canonical.push(':');
            canonical.push_str(outcome.as_str());
        }
        BatchActionSpec::QueueMessage {
            channel,
            purpose,
            payload,
        } => {
            canonical.push_str(channel.as_str());
            canonical.push(':');
            canonical.push_str(purpose.as_str());
            canonical.push(':');
            canonical.push_str(payload.trim());
        }
        BatchActionSpec::CreateStaffTask {
            title,
            priority,
            assigned_user_id,
            assigned_role_id,
            due_on,
            ..
        } => {
            canonical.push_str(title.trim());
            canonical.push(':');
            canonical.push_str(priority.as_str());
            canonical.push(':');
            canonical.push_str(assigned_user_id.as_deref().unwrap_or(""));
            canonical.push(':');
            canonical.push_str(assigned_role_id.as_deref().unwrap_or(""));
            canonical.push(':');
            if let Some(day) = due_on {
                canonical.push_str(&crate::dates::date_text(day.0));
            }
        }
    }
    canonical.push('\n');
    for item in items {
        canonical.push_str(&item.row_key);
        canonical.push('|');
        canonical.push_str(item.patient_id.as_deref().unwrap_or(""));
        canonical.push('\n');
    }
    sha256_hex(canonical.as_bytes())
}

fn map_report_err(failure: ReportError) -> CommandError {
    match failure {
        ReportError::Command(inner) => inner,
        ReportError::NotFound => CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::UnknownWorklist,
        )),
        ReportError::Invalid(field) => CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::UnsupportedFilter(field.to_string()),
        )),
        ReportError::InvalidDate | ReportError::MissingDate(_) => {
            CommandError::WorklistBatch(WorklistBatchError::Refused(
                WorklistBatchRefusal::UnsupportedFilter("dates".to_string()),
            ))
        }
    }
}

fn batch_error_from_command(failure: CommandError) -> WorklistBatchError {
    match failure {
        CommandError::WorklistBatch(inner) => inner,
        CommandError::Database(inner) => WorklistBatchError::Database(inner),
        other => {
            WorklistBatchError::Refused(WorklistBatchRefusal::ActionFailed(format!("{other:?}")))
        }
    }
}
