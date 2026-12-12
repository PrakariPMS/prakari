use chrono::{DateTime, FixedOffset, NaiveDate};
use rusqlite::OptionalExtension;
use serde_json::json;

use crate::bundle_import::batch::{
    BatchCtx, BatchSpec, external_id_exists, historical_noon_utc, lookup_procedure_code,
};
use crate::bundle_import::clinical::{ENTITY_PROCEDURE, ParsedTarget, parse_target};
use crate::bundle_import::core_entities::{BundleOrganization, ENTITY_PROVIDER};
use crate::bundle_import::schedule::attach_imported_appointment_item;
use crate::bundle_import::types::*;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::commands::{self, CommandError, CommandRequest};
use crate::db::Db;
use crate::documents::REGISTERED_EVENT;
use crate::ids::new_ulid;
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

const IMPORT: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};

const PLAN_TABLE: &str = concat!("treatment", "_plan");
const PLAN_ITEM_TABLE: &str = concat!("treatment", "_plan_item");
pub(crate) const ENTITY_TREATMENT_PLAN: &str = PLAN_TABLE;
pub(crate) const ENTITY_TREATMENT_PLAN_ITEM: &str = PLAN_ITEM_TABLE;
pub(crate) const ENTITY_CLINICAL_NOTE: &str = "clinical_note";
pub(crate) const ENTITY_PERIO_EXAM: &str = "perio_exam";
pub(crate) const ENTITY_DOCUMENT: &str = "document";

const SCHEMA_VERSION: i64 = 1;
const SITES_PER_FULL_ARCH_EXAM: i64 = 192;

pub fn import_bundle_treatment_plans(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    plans: &[TreatmentPlanRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_TREATMENT_PLANS,
        category: PLAN_TABLE,
        source_table: TREATMENT_PLANS_FILE,
        skipped_key: keys::TREATMENT_PLANS_SKIPPED,
        imported_key: keys::TREATMENT_PLANS,
    };
    let mut summary = Summary::default();
    commands::run(
        db,
        IMPORT_TREATMENT_PLANS,
        request,
        IMPORT,
        |db, command| {
            let mut ctx = BatchCtx::new(
                db,
                request,
                command,
                organization,
                &mut summary,
                exceptions,
                SPEC,
            );
            for row in plans {
                import_one_treatment_plan(&mut ctx, row)?;
            }
            Ok(organization.practice_id.clone())
        },
    )?;
    Ok(summary)
}

fn import_one_treatment_plan(
    ctx: &mut BatchCtx<'_>,
    row: &TreatmentPlanRow,
) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_TREATMENT_PLAN, &row.source_id, "plan")? {
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let resolved_items = resolve_plan_items(ctx, &row.items)?;
    if resolved_items.is_empty() {
        ctx.skip(&row.source_id, "plan has no valid importable items");
        return Ok(());
    }

    let plan_day = row.presented_on.as_deref().or_else(|| {
        resolved_items
            .iter()
            .filter_map(|(item, _, _)| {
                item.presented_on
                    .as_deref()
                    .and_then(|raw| NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok())
            })
            .min()
            .and_then(|earliest| {
                resolved_items.iter().find_map(|(item, _, _)| {
                    item.presented_on.as_deref().filter(|raw| {
                        NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok() == Some(earliest)
                    })
                })
            })
    });
    let plan_recorded_at = match historical_noon_utc(ctx.db, &ctx.org.practice_id, plan_day) {
        Some(ts) => ts,
        None => {
            ctx.record_date_fallback(&row.source_id, "plan.presented_on");
            ctx.db.now_utc()
        }
    };

    let plan_id = new_ulid(ctx.db)?;
    let version_id = new_ulid(ctx.db)?;
    let version_payload = crate::db::to_json(&json!({
        "version_id": version_id,
        "version_number": 1,
        "label": row.label,
    }))?;
    chart_events::append_event(
        ctx.db,
        ctx.command,
        plan_recorded_at,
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
        append_plan_item_events(
            ctx,
            &chart_id,
            &plan_id,
            &version_id,
            item,
            row.presented_on.as_deref(),
            &procedure_code_id,
            &target,
        )?;
    }

    ctx.finish_row(
        Some((ENTITY_TREATMENT_PLAN, &row.source_id)),
        PLAN_TABLE,
        &plan_id,
        Some(&patient_id),
    )
}

fn resolve_plan_items<'a>(
    ctx: &mut BatchCtx<'_>,
    items: &'a [TreatmentPlanItemRow],
) -> rusqlite::Result<Vec<(&'a TreatmentPlanItemRow, String, ParsedTarget)>> {
    let mut resolved = Vec::new();
    for item in items {
        if external_id_exists(
            ctx.db,
            &ctx.org.source_system,
            ENTITY_TREATMENT_PLAN_ITEM,
            &item.source_id,
        )? {
            ctx.skip_as(
                keys::TREATMENT_PLAN_ITEMS_SKIPPED,
                PLAN_ITEM_TABLE,
                &item.source_id,
                "duplicate plan item source_id skipped",
            );
            continue;
        }
        let Some((procedure_code_id, _)) =
            lookup_procedure_code(ctx.db, &ctx.org.practice_id, &item.code)?
        else {
            ctx.skip_as(
                keys::TREATMENT_PLAN_ITEMS_SKIPPED,
                PLAN_ITEM_TABLE,
                &item.source_id,
                format!("unknown procedure code '{}'", item.code),
            );
            continue;
        };
        let target = match parse_target(item.tooth.as_deref(), item.surfaces.as_deref()) {
            Ok(target) => target,
            Err(reason) => {
                ctx.skip_as(
                    keys::TREATMENT_PLAN_ITEMS_SKIPPED,
                    PLAN_ITEM_TABLE,
                    &item.source_id,
                    reason,
                );
                continue;
            }
        };
        resolved.push((item, procedure_code_id, target));
    }
    Ok(resolved)
}

#[allow(clippy::too_many_arguments)]
fn append_plan_item_events(
    ctx: &mut BatchCtx<'_>,
    chart_id: &str,
    plan_id: &str,
    version_id: &str,
    item: &TreatmentPlanItemRow,
    plan_presented_on: Option<&str>,
    procedure_code_id: &str,
    target: &ParsedTarget,
) -> rusqlite::Result<()> {
    let item_recorded_at = match historical_noon_utc(
        ctx.db,
        &ctx.org.practice_id,
        item.presented_on.as_deref().or(plan_presented_on),
    ) {
        Some(ts) => ts,
        None => {
            ctx.record_date_fallback(&item.source_id, "plan.item_presented_on");
            ctx.db.now_utc()
        }
    };
    let item_id = new_ulid(ctx.db)?;
    let item_payload = plan_item_payload(version_id, &item_id, procedure_code_id, item, target)?;
    chart_events::append_event(
        ctx.db,
        ctx.command,
        item_recorded_at,
        &NewEvent {
            chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: plan_id,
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
            ctx.db,
            ctx.command,
            item_recorded_at,
            &NewEvent {
                chart_id,
                stream_type: StreamType::TreatmentPlan,
                stream_id: plan_id,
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
            ctx.db,
            ctx.command,
            item_recorded_at,
            &NewEvent {
                chart_id,
                stream_type: StreamType::TreatmentPlan,
                stream_id: plan_id,
                event_type: ITEM_DECLINED_EVENT,
                schema_version: SCHEMA_VERSION,
                payload: &decision_payload,
            },
        )?;
    }
    ctx.record_external_id(ENTITY_TREATMENT_PLAN_ITEM, &item.source_id, &item_id)?;
    if let Some(apt_src) = item.appointment_source_id.as_deref() {
        attach_imported_appointment_item(
            ctx,
            &item.source_id,
            chart_id,
            apt_src,
            Some(&item_id),
            None,
        )?;
    }
    ctx.summary.add(keys::TREATMENT_PLAN_ITEMS, 1);
    Ok(())
}

pub fn import_bundle_clinical_notes(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    notes: &[ClinicalNoteRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_CLINICAL_NOTES,
        category: "clinical_note",
        source_table: CLINICAL_NOTES_FILE,
        skipped_key: keys::CLINICAL_NOTES_SKIPPED,
        imported_key: keys::CLINICAL_NOTES,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_CLINICAL_NOTES, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in notes {
            if ctx.skip_if_duplicate(ENTITY_CLINICAL_NOTE, &row.source_id, "clinical_note")? {
                continue;
            }
            let Some((patient_id, chart_id)) =
                ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
            else {
                continue;
            };
            let recorded_at = match row
                .authored_at
                .as_deref()
                .and_then(|raw| DateTime::<FixedOffset>::parse_from_rfc3339(raw).ok())
                .map(|dt| dt.naive_utc())
            {
                Some(ts) => ts,
                None => {
                    ctx.record_date_fallback(&row.source_id, "clinical_note.authored_at");
                    ctx.db.now_utc()
                }
            };
            let body = format_imported_note_body(row);
            let note_id = new_ulid(ctx.db)?;
            let rev_payload = crate::db::to_json(&json!({ "body": body }))?;
            let rev_event = chart_events::append_event(
                ctx.db,
                ctx.command,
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
                    ctx.db,
                    ctx.command,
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
            ctx.finish_row(
                Some((ENTITY_CLINICAL_NOTE, &row.source_id)),
                "note",
                &note_id,
                Some(&patient_id),
            )?;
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
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_PERIO_EXAMS,
        category: "perio_exam",
        source_table: PERIO_EXAMS_FILE,
        skipped_key: keys::PERIO_EXAMS_SKIPPED,
        imported_key: keys::PERIO_EXAMS,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_PERIO_EXAMS, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in exams {
            import_one_perio_exam(&mut ctx, row)?;
        }
        Ok(organization.practice_id.clone())
    })?;
    Ok(summary)
}

fn import_one_perio_exam(ctx: &mut BatchCtx<'_>, row: &PerioExamRow) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_PERIO_EXAM, &row.source_id, "perio_exam")? {
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let entry_items = build_perio_entries(ctx, row);
    if entry_items.is_empty() {
        ctx.skip(&row.source_id, "perio exam had no valid measurements");
        return Ok(());
    }

    let exam_recorded_at =
        match historical_noon_utc(ctx.db, &ctx.org.practice_id, Some(&row.exam_on)) {
            Some(ts) => ts,
            None => {
                ctx.record_date_fallback(&row.source_id, "perio_exam.exam_on");
                ctx.db.now_utc()
            }
        };
    let reading_count = entry_items.len() as i64;
    let exam_id = new_ulid(ctx.db)?;
    let entries_json = format!("[{}]", entry_items.join(","));
    let entries_value: serde_json::Value = crate::db::from_json(&entries_json)?;
    let recorded_payload = crate::db::to_json(&json!({
        "exam_on": row.exam_on,
        "entries": entries_value,
    }))?;
    chart_events::append_event(
        ctx.db,
        ctx.command,
        exam_recorded_at,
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
            ctx.db,
            ctx.command,
            exam_recorded_at,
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
    ctx.finish_row(
        Some((ENTITY_PERIO_EXAM, &row.source_id)),
        "perio_exam",
        &exam_id,
        Some(&patient_id),
    )?;
    ctx.summary.add(keys::PERIO_READINGS, reading_count);
    Ok(())
}

fn build_perio_entries(ctx: &mut BatchCtx<'_>, row: &PerioExamRow) -> Vec<String> {
    let mut entry_items = Vec::new();
    for reading in &row.readings {
        let furcation = match reading.furcation {
            Some(grade) if is_valid_furcation_site(reading.tooth, &reading.site) => Some(grade),
            Some(grade) => {
                ctx.warn_as(
                    "perio_reading",
                    &row.source_id,
                    format!(
                        "invalid furcation {grade} on tooth {} site {} dropped",
                        reading.tooth, reading.site
                    ),
                );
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
    }
    entry_items
}

pub fn import_bundle_documents(
    db: &Db,
    request: &CommandRequest,
    organization: &BundleOrganization,
    documents: &[DocumentRow],
    exceptions: &mut Vec<ImportException>,
) -> Result<Summary, CommandError> {
    const SPEC: BatchSpec = BatchSpec {
        operation: IMPORT_DOCUMENTS,
        category: "document",
        source_table: DOCUMENTS_FILE,
        skipped_key: keys::DOCUMENTS_SKIPPED,
        imported_key: keys::DOCUMENTS,
    };
    let mut summary = Summary::default();
    commands::run(db, IMPORT_DOCUMENTS, request, IMPORT, |db, command| {
        let mut ctx = BatchCtx::new(
            db,
            request,
            command,
            organization,
            &mut summary,
            exceptions,
            SPEC,
        );
        for row in documents {
            import_one_document(&mut ctx, row)?;
        }
        Ok(organization.practice_id.clone())
    })?;
    Ok(summary)
}

fn import_one_document(ctx: &mut BatchCtx<'_>, row: &DocumentRow) -> rusqlite::Result<()> {
    if ctx.skip_if_duplicate(ENTITY_DOCUMENT, &row.source_id, "document")? {
        return Ok(());
    }
    let Some((patient_id, chart_id)) =
        ctx.require_patient_chart(&row.source_id, &row.patient_source_id)?
    else {
        return Ok(());
    };
    let path_exists: Option<i64> = ctx
        .db
        .conn()
        .query_row(
            "SELECT 1 FROM document WHERE relative_path = ?1 LIMIT 1",
            [&row.relative_path],
            |r| r.get(0),
        )
        .optional()?;
    if path_exists.is_some() {
        ctx.skip(
            &row.source_id,
            format!("duplicate document relative_path '{}'", row.relative_path),
        );
        return Ok(());
    }

    let provider_id = ctx.optional_ref(ENTITY_PROVIDER, row.provider_source_id.as_deref())?;
    let procedure_id = ctx.optional_ref(ENTITY_PROCEDURE, row.procedure_source_id.as_deref())?;
    let doc_id = new_ulid(ctx.db)?;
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
    let doc_recorded_at =
        match historical_noon_utc(ctx.db, &ctx.org.practice_id, row.acquired_on.as_deref()) {
            Some(ts) => ts,
            None => {
                ctx.record_date_fallback(&row.source_id, "document.acquired_on");
                ctx.db.now_utc()
            }
        };
    chart_events::append_event(
        ctx.db,
        ctx.command,
        doc_recorded_at,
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
        ctx.summary.add(keys::DOCUMENTS_LEGACY_REFERENCES, 1);
    }
    ctx.finish_row(
        Some((ENTITY_DOCUMENT, &row.source_id)),
        "document",
        &doc_id,
        Some(&patient_id),
    )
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
