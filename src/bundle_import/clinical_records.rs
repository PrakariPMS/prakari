use chrono::{DateTime, FixedOffset};
use rusqlite::OptionalExtension;
use serde_json::json;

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
                let version_payload = crate::db::to_json(&json!({
                    "version_id": version_id,
                    "version_number": 1,
                    "label": row.label,
                }))?;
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
                        let decision_payload = crate::db::to_json(&json!({
                            "item_id": item_id,
                            "estimate_id": serde_json::Value::Null,
                        }))?;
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
                        let decision_payload = crate::db::to_json(&json!({
                            "item_id": item_id,
                            "reason": serde_json::Value::Null,
                            "follow_up_on": serde_json::Value::Null,
                            "estimate_id": serde_json::Value::Null,
                        }))?;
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
            let rev_payload = crate::db::to_json(&json!({ "body": body }))?;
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
                let sign_payload = crate::db::to_json(&json!({ "revision_event_id": rev_event }))?;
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
            let entries_value: serde_json::Value = crate::db::from_json(&entries_json)?;
            let recorded_payload = crate::db::to_json(&json!({
                "exam_on": row.exam_on,
                "entries": entries_value,
            }))?;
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
                let finished_payload = crate::db::to_json(&json!({
                    "sites_assessed": reading_count,
                    "sites_eligible": SITES_PER_FULL_ARCH_EXAM,
                    "acknowledged_incomplete": true,
                }))?;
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
            let doc_id = new_ulid(db)?;
            let payload = crate::db::to_json(&json!({
                "relative_path": row.relative_path,
                "checksum": row.checksum,
                "kind": row.kind,
                "media_type": row.media_type,
                "teeth": row.teeth,
                "procedure_id": procedure_id,
                "provider_id": provider_id,
                "acquired_on": row.acquired_on.as_deref(),
            }))?;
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
    version_id: &str,
    item_id: &str,
    procedure_code_id: &str,
    item: &TreatmentPlanItemRow,
    target: &ParsedTarget,
) -> rusqlite::Result<String> {
    let target_json = match target {
        ParsedTarget::WholeMouth => serde_json::Value::Null,
        ParsedTarget::Tooth { tooth, surfaces } => json!({
            "numbering_system": "universal",
            "tooth": tooth.as_str(),
            "surfaces": surfaces.as_deref(),
            "region_kind": serde_json::Value::Null,
            "region": serde_json::Value::Null,
        }),
    };
    crate::db::to_json(&json!({
        "version_id": version_id,
        "item_id": item_id,
        "procedure_code_id": procedure_code_id,
        "phase": item.phase,
        "material": item.material.as_deref(),
        "alloy": item.alloy.as_deref(),
        "target": target_json,
    }))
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
