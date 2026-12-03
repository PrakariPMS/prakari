use chrono::{DateTime, FixedOffset};
use rusqlite::{OptionalExtension, params};

use crate::bundle_import::clinical::{
    ENTITY_PROCEDURE, ParsedTarget, lookup_patient_chart, lookup_procedure_code, parse_target,
};
use crate::bundle_import::core_entities::{
    BundleOrganization, ENTITY_PROVIDER, external_id_exists, lookup_external_id,
};
use crate::bundle_import::types::*;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::commands::{self, CommandError, CommandRequest};
use crate::db::Db;
use crate::documents::REGISTERED_EVENT;
use crate::ids::new_ulid;
use crate::imports;
use crate::notes::{REVISION_ADDED_EVENT, SIGNED_EVENT};
use crate::perio::exam_lifecycle::ExamEvent;
use crate::permissions::{Access, Permission};
use crate::plans::{
    ITEM_ACCEPTED_EVENT, ITEM_ADDED_EVENT, ITEM_DECLINED_EVENT, VERSION_CREATED_EVENT,
};

const IMPORT_TREATMENT_PLANS: &str = "import_bundle_treatment_plans";
const IMPORT_CLINICAL_NOTES: &str = "import_bundle_clinical_notes";
const IMPORT_PERIO_EXAMS: &str = "import_bundle_perio_exams";
const IMPORT_DOCUMENTS: &str = "import_bundle_documents";

const PLAN_TABLE: &str = concat!("treatment", "_plan");
const PLAN_ITEM_TABLE: &str = concat!("treatment", "_plan_item");
pub(crate) const ENTITY_TREATMENT_PLAN: &str = PLAN_TABLE;
pub(crate) const ENTITY_TREATMENT_PLAN_ITEM: &str = PLAN_ITEM_TABLE;
pub(crate) const ENTITY_CLINICAL_NOTE: &str = "clinical_note";
pub(crate) const ENTITY_PERIO_EXAM: &str = "perio_exam";
pub(crate) const ENTITY_DOCUMENT: &str = "document";

const SCHEMA_VERSION: i64 = 1;
const SITES_PER_FULL_ARCH_EXAM: i64 = 192;

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

pub fn import_bundle_treatment_plans(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    plans: &[TreatmentPlanRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_TREATMENT_PLANS,
        request,
        IMPORT,
        |db, command| {
            for row in plans {
                if external_id_exists(
                    db,
                    &organization.source_system,
                    ENTITY_TREATMENT_PLAN,
                    &row.source_id,
                )? {
                    summary.add(keys::TREATMENT_PLANS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: PLAN_TABLE.to_string(),
                        source_table: TREATMENT_PLANS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "duplicate plan source_id skipped".to_string(),
                    });
                    continue;
                }
                let Some((patient_id, chart_id)) =
                    lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
                else {
                    summary.add(keys::TREATMENT_PLANS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: PLAN_TABLE.to_string(),
                        source_table: TREATMENT_PLANS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: format!("patient {} not imported", row.patient_source_id),
                    });
                    continue;
                };

                let mut resolved_items = Vec::new();
                for item in &row.items {
                    if external_id_exists(
                        db,
                        &organization.source_system,
                        ENTITY_TREATMENT_PLAN_ITEM,
                        &item.source_id,
                    )? {
                        summary.add(keys::TREATMENT_PLAN_ITEMS_SKIPPED, 1);
                        exceptions.push(ImportException {
                            category: PLAN_ITEM_TABLE.to_string(),
                            source_table: TREATMENT_PLANS_FILE.to_string(),
                            source_id: item.source_id.clone(),
                            reason: "duplicate plan item source_id skipped".to_string(),
                        });
                        continue;
                    }
                    let Some((procedure_code_id, _)) =
                        lookup_procedure_code(db, &organization.practice_id, &item.code)?
                    else {
                        summary.add(keys::TREATMENT_PLAN_ITEMS_SKIPPED, 1);
                        exceptions.push(ImportException {
                            category: PLAN_ITEM_TABLE.to_string(),
                            source_table: TREATMENT_PLANS_FILE.to_string(),
                            source_id: item.source_id.clone(),
                            reason: format!("unknown procedure code '{}'", item.code),
                        });
                        continue;
                    };
                    let target = match parse_target(item.tooth.as_deref(), item.surfaces.as_deref())
                    {
                        Ok(target) => target,
                        Err(reason) => {
                            summary.add(keys::TREATMENT_PLAN_ITEMS_SKIPPED, 1);
                            exceptions.push(ImportException {
                                category: PLAN_ITEM_TABLE.to_string(),
                                source_table: TREATMENT_PLANS_FILE.to_string(),
                                source_id: item.source_id.clone(),
                                reason,
                            });
                            continue;
                        }
                    };
                    resolved_items.push((item, procedure_code_id, target));
                }

                if resolved_items.is_empty() {
                    summary.add(keys::TREATMENT_PLANS_SKIPPED, 1);
                    exceptions.push(ImportException {
                        category: PLAN_TABLE.to_string(),
                        source_table: TREATMENT_PLANS_FILE.to_string(),
                        source_id: row.source_id.clone(),
                        reason: "plan has no valid importable items".to_string(),
                    });
                    continue;
                }

                let plan_id = new_ulid(db)?;
                let version_id = new_ulid(db)?;
                let version_payload: String = db.conn().query_row(
                    "SELECT json_object('version_id', ?1, 'version_number', 1, 'label', ?2)",
                    params![version_id, &row.label],
                    |r| r.get(0),
                )?;
                chart_events::append_event(
                    db,
                    command,
                    db.now_utc(),
                    &NewEvent {
                        chart_id: &chart_id,
                        stream_type: StreamType::TreatmentPlan,
                        stream_id: &plan_id,
                        event_type: VERSION_CREATED_EVENT,
                        schema_version: SCHEMA_VERSION,
                        payload: &version_payload,
                    },
                )?;

                for (item, procedure_code_id, target) in resolved_items {
                    let item_id = new_ulid(db)?;
                    let item_payload = plan_item_payload(
                        db,
                        &version_id,
                        &item_id,
                        &procedure_code_id,
                        item,
                        &target,
                    )?;
                    chart_events::append_event(
                        db,
                        command,
                        db.now_utc(),
                        &NewEvent {
                            chart_id: &chart_id,
                            stream_type: StreamType::TreatmentPlan,
                            stream_id: &plan_id,
                            event_type: ITEM_ADDED_EVENT,
                            schema_version: SCHEMA_VERSION,
                            payload: &item_payload,
                        },
                    )?;
                    if item.status == "accepted" {
                        let decision_payload: String = db.conn().query_row(
                            "SELECT json_object('item_id', ?1, 'estimate_id', NULL)",
                            [&item_id],
                            |r| r.get(0),
                        )?;
                        chart_events::append_event(
                            db,
                            command,
                            db.now_utc(),
                            &NewEvent {
                                chart_id: &chart_id,
                                stream_type: StreamType::TreatmentPlan,
                                stream_id: &plan_id,
                                event_type: ITEM_ACCEPTED_EVENT,
                                schema_version: SCHEMA_VERSION,
                                payload: &decision_payload,
                            },
                        )?;
                    } else if item.status == "declined" {
                        let decision_payload: String = db.conn().query_row(
                            "SELECT json_object('item_id', ?1, 'reason', NULL, \
                                            'follow_up_on', NULL, 'estimate_id', NULL)",
                            [&item_id],
                            |r| r.get(0),
                        )?;
                        chart_events::append_event(
                            db,
                            command,
                            db.now_utc(),
                            &NewEvent {
                                chart_id: &chart_id,
                                stream_type: StreamType::TreatmentPlan,
                                stream_id: &plan_id,
                                event_type: ITEM_DECLINED_EVENT,
                                schema_version: SCHEMA_VERSION,
                                payload: &decision_payload,
                            },
                        )?;
                    }
                    imports::record_external_identifier(
                        db,
                        &organization.source_system,
                        ENTITY_TREATMENT_PLAN_ITEM,
                        &item.source_id,
                        &item_id,
                    )?;
                    summary.add(keys::TREATMENT_PLAN_ITEMS, 1);
                }

                imports::record_external_identifier(
                    db,
                    &organization.source_system,
                    ENTITY_TREATMENT_PLAN,
                    &row.source_id,
                    &plan_id,
                )?;
                commands::audit_success(
                    db,
                    request,
                    IMPORT_TREATMENT_PLANS,
                    PLAN_TABLE,
                    &plan_id,
                    Some(&patient_id),
                    command,
                )?;
                summary.add(keys::TREATMENT_PLANS, 1);
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

pub fn import_bundle_clinical_notes(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    notes: &[ClinicalNoteRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_CLINICAL_NOTES, request, IMPORT, |db, command| {
        for row in notes {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_CLINICAL_NOTE,
                &row.source_id,
            )? {
                summary.add(keys::CLINICAL_NOTES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "clinical_note".to_string(),
                    source_table: CLINICAL_NOTES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate clinical_note source_id skipped".to_string(),
                });
                continue;
            }
            let Some((patient_id, chart_id)) =
                lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
            else {
                summary.add(keys::CLINICAL_NOTES_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "clinical_note".to_string(),
                    source_table: CLINICAL_NOTES_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {} not imported", row.patient_source_id),
                });
                continue;
            };

            let recorded_at = row
                .authored_at
                .as_deref()
                .and_then(|raw| DateTime::<FixedOffset>::parse_from_rfc3339(raw).ok())
                .map(|dt| dt.naive_utc())
                .unwrap_or_else(|| db.now_utc());
            let body = format_imported_note_body(row);
            let note_id = new_ulid(db)?;
            let rev_payload: String =
                db.conn()
                    .query_row("SELECT json_object('body', ?1)", [&body], |r| r.get(0))?;
            let rev_event = chart_events::append_event(
                db,
                command,
                recorded_at,
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::Note,
                    stream_id: &note_id,
                    event_type: REVISION_ADDED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &rev_payload,
                },
            )?;
            if row.signed {
                let sign_payload: String = db.conn().query_row(
                    "SELECT json_object('revision_event_id', ?1)",
                    [&rev_event],
                    |r| r.get(0),
                )?;
                chart_events::append_event(
                    db,
                    command,
                    recorded_at,
                    &NewEvent {
                        chart_id: &chart_id,
                        stream_type: StreamType::Note,
                        stream_id: &note_id,
                        event_type: SIGNED_EVENT,
                        schema_version: SCHEMA_VERSION,
                        payload: &sign_payload,
                    },
                )?;
            }
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_CLINICAL_NOTE,
                &row.source_id,
                &note_id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_CLINICAL_NOTES,
                "note",
                &note_id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::CLINICAL_NOTES, 1);
        }
        Ok(organization.practice_id.clone())
    })?;
    Ok(summary)
}

pub fn import_bundle_perio_exams(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    exams: &[PerioExamRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PERIO_EXAMS, request, IMPORT, |db, command| {
        for row in exams {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_PERIO_EXAM,
                &row.source_id,
            )? {
                summary.add(keys::PERIO_EXAMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "perio_exam".to_string(),
                    source_table: PERIO_EXAMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate perio_exam source_id skipped".to_string(),
                });
                continue;
            }
            let Some((patient_id, chart_id)) =
                lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
            else {
                summary.add(keys::PERIO_EXAMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "perio_exam".to_string(),
                    source_table: PERIO_EXAMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {} not imported", row.patient_source_id),
                });
                continue;
            };

            let mut entry_items = Vec::new();
            let mut reading_count: i64 = 0;
            for reading in &row.readings {
                let furcation = match reading.furcation {
                    Some(grade) if is_valid_furcation_site(reading.tooth, &reading.site) => {
                        Some(grade)
                    }
                    Some(grade) => {
                        exceptions.push(ImportException {
                            category: "perio_reading".to_string(),
                            source_table: PERIO_EXAMS_FILE.to_string(),
                            source_id: row.source_id.clone(),
                            reason: format!(
                                "invalid furcation {grade} on tooth {} site {} dropped",
                                reading.tooth, reading.site
                            ),
                        });
                        None
                    }
                    None => None,
                };
                if reading.depth_mm.is_none()
                    && reading.recession_mm.is_none()
                    && reading.bleeding.is_none()
                    && reading.suppuration.is_none()
                    && reading.mobility.is_none()
                    && furcation.is_none()
                    && reading.mgj_mm.is_none()
                {
                    continue;
                }
                entry_items.push(format!(
                    "{{\"first_tooth\":{},\"last_tooth\":{},\"sites\":[\"{}\"],\"depth_mm\":{},\"under_threshold\":false,\"bleeding\":{},\"suppuration\":{},\"recession_mm\":{},\"mobility\":{},\"furcation\":{},\"mgj_mm\":{},\"mucogingival_defect\":null,\"plaque\":null,\"calculus\":null}}",
                    reading.tooth,
                    reading.tooth,
                    reading.site,
                    opt_i64(reading.depth_mm),
                    opt_bool(reading.bleeding),
                    opt_bool(reading.suppuration),
                    opt_i64(reading.recession_mm),
                    opt_i64(reading.mobility),
                    opt_i64(furcation),
                    opt_i64(reading.mgj_mm),
                ));
                reading_count += 1;
            }
            if entry_items.is_empty() {
                summary.add(keys::PERIO_EXAMS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "perio_exam".to_string(),
                    source_table: PERIO_EXAMS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "perio exam had no valid measurements".to_string(),
                });
                continue;
            }

            let exam_id = new_ulid(db)?;
            let entries_json = format!("[{}]", entry_items.join(","));
            let recorded_payload: String = db.conn().query_row(
                "SELECT json_object('exam_on', ?1, 'entries', json(?2))",
                params![&row.exam_on, &entries_json],
                |r| r.get(0),
            )?;
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::PerioExam,
                    stream_id: &exam_id,
                    event_type: ExamEvent::RECORDED,
                    schema_version: SCHEMA_VERSION,
                    payload: &recorded_payload,
                },
            )?;
            if row.finished {
                let finished_payload: String = db.conn().query_row(
                    "SELECT json_object('sites_assessed', ?1, 'sites_eligible', ?2, \
                                        'acknowledged_incomplete', json('true'))",
                    params![reading_count, SITES_PER_FULL_ARCH_EXAM],
                    |r| r.get(0),
                )?;
                chart_events::append_event(
                    db,
                    command,
                    db.now_utc(),
                    &NewEvent {
                        chart_id: &chart_id,
                        stream_type: StreamType::PerioExam,
                        stream_id: &exam_id,
                        event_type: ExamEvent::FINISHED,
                        schema_version: SCHEMA_VERSION,
                        payload: &finished_payload,
                    },
                )?;
            }
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_PERIO_EXAM,
                &row.source_id,
                &exam_id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_PERIO_EXAMS,
                "perio_exam",
                &exam_id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::PERIO_EXAMS, 1);
            summary.add(keys::PERIO_READINGS, reading_count);
        }
        Ok(organization.practice_id.clone())
    })?;
    Ok(summary)
}

pub fn import_bundle_documents(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    documents: &[DocumentRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    let mut summary = Summary::default();
    commands::run(db, IMPORT_DOCUMENTS, request, IMPORT, |db, command| {
        for row in documents {
            if external_id_exists(
                db,
                &organization.source_system,
                ENTITY_DOCUMENT,
                &row.source_id,
            )? {
                summary.add(keys::DOCUMENTS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "document".to_string(),
                    source_table: DOCUMENTS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: "duplicate document source_id skipped".to_string(),
                });
                continue;
            }
            let Some((patient_id, chart_id)) =
                lookup_patient_chart(db, &organization.source_system, &row.patient_source_id)?
            else {
                summary.add(keys::DOCUMENTS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "document".to_string(),
                    source_table: DOCUMENTS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("patient {} not imported", row.patient_source_id),
                });
                continue;
            };
            let path_exists: Option<i64> = db
                .conn()
                .query_row(
                    "SELECT 1 FROM document WHERE relative_path = ?1 LIMIT 1",
                    [&row.relative_path],
                    |r| r.get(0),
                )
                .optional()?;
            if path_exists.is_some() {
                summary.add(keys::DOCUMENTS_SKIPPED, 1);
                exceptions.push(ImportException {
                    category: "document".to_string(),
                    source_table: DOCUMENTS_FILE.to_string(),
                    source_id: row.source_id.clone(),
                    reason: format!("duplicate document relative_path '{}'", row.relative_path),
                });
                continue;
            }

            let provider_id = match &row.provider_source_id {
                Some(source_id) => {
                    lookup_external_id(db, &organization.source_system, ENTITY_PROVIDER, source_id)?
                }
                None => None,
            };
            let procedure_id = match &row.procedure_source_id {
                Some(source_id) => lookup_external_id(
                    db,
                    &organization.source_system,
                    ENTITY_PROCEDURE,
                    source_id,
                )?,
                None => None,
            };
            let teeth_json = serde_json::to_string(&row.teeth).unwrap_or_else(|_| "[]".to_string());
            let doc_id = new_ulid(db)?;
            let payload: String = db.conn().query_row(
                "SELECT json_object( \
                    'relative_path', ?1, 'checksum', ?2, 'kind', ?3, 'media_type', ?4, \
                    'teeth', json(?5), 'procedure_id', ?6, 'provider_id', ?7, 'acquired_on', ?8)",
                params![
                    &row.relative_path,
                    &row.checksum,
                    &row.kind,
                    &row.media_type,
                    teeth_json,
                    procedure_id,
                    provider_id,
                    row.acquired_on.as_deref(),
                ],
                |r| r.get(0),
            )?;
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::Document,
                    stream_id: &doc_id,
                    event_type: REGISTERED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )?;
            if row.legacy_reference.is_some() {
                summary.add(keys::DOCUMENTS_LEGACY_REFERENCES, 1);
            }
            imports::record_external_identifier(
                db,
                &organization.source_system,
                ENTITY_DOCUMENT,
                &row.source_id,
                &doc_id,
            )?;
            commands::audit_success(
                db,
                request,
                IMPORT_DOCUMENTS,
                "document",
                &doc_id,
                Some(&patient_id),
                command,
            )?;
            summary.add(keys::DOCUMENTS, 1);
        }
        Ok(organization.practice_id.clone())
    })?;
    Ok(summary)
}

fn plan_item_payload(
    db: &Db,
    version_id: &str,
    item_id: &str,
    procedure_code_id: &str,
    item: &TreatmentPlanItemRow,
    target: &ParsedTarget,
) -> rusqlite::Result<String> {
    let (has_target, tooth, surfaces) = match target {
        ParsedTarget::WholeMouth => (false, None, None),
        ParsedTarget::Tooth { tooth, surfaces } => {
            (true, Some(tooth.as_str()), surfaces.as_deref())
        }
    };
    db.conn().query_row(
        "SELECT json_object( \
           'version_id', ?1, 'item_id', ?2, 'procedure_code_id', ?3, \
           'phase', ?4, 'material', ?5, 'alloy', ?6, \
           'target', CASE WHEN ?7 THEN json_object( \
             'numbering_system', 'universal', 'tooth', ?8, 'surfaces', ?9, \
             'region_kind', NULL, 'region', NULL) ELSE NULL END)",
        params![
            version_id,
            item_id,
            procedure_code_id,
            item.phase,
            item.material.as_deref(),
            item.alloy.as_deref(),
            i64::from(has_target),
            tooth,
            surfaces,
        ],
        |r| r.get(0),
    )
}

fn format_imported_note_body(row: &ClinicalNoteRow) -> String {
    let mut header_parts = vec![format!("Imported {}", row.kind)];
    if let Some(authored_at) = &row.authored_at {
        header_parts.push(authored_at.clone());
    }
    if let Some(author) = &row.author_name {
        header_parts.push(author.clone());
    }
    format!("[{}]\n{}", header_parts.join(" · "), row.body.trim())
}

fn is_valid_furcation_site(tooth: i64, site: &str) -> bool {
    (matches!(tooth, 1..=3 | 14..=16) && matches!(site, "B" | "ML" | "DL"))
        || (matches!(tooth, 17..=19 | 30..=32) && matches!(site, "B" | "L"))
        || (matches!(tooth, 5 | 12) && matches!(site, "MB" | "DB"))
}

fn opt_i64(value: Option<i64>) -> String {
    value.map_or_else(|| "null".to_string(), |v| v.to_string())
}

fn opt_bool(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    }
}
