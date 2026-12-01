use std::collections::BTreeMap;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::clinical::{self, ClinicalError};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::organization;
use crate::permissions::{Access, Permission};
use crate::prescribing::{
    self, AllergyAlert, AllergyRecord, DeaSchedule, PregnancyCategory, PregnancyWarning,
};

const PRESCRIPTION_TABLE: &str = "prescription";
const PRESCRIPTION_ANNOTATION_TABLE: &str = "prescription_annotation";
const CHECK_SAFETY_ACTION: &str = "check_safety";
const LIST_PRESCRIPTIONS_ACTION: &str = "list_prescriptions";
const WRITE_PRESCRIPTION_ACTION: &str = "write_prescription";
const OVERRIDE_ALLERGY_ACTION: &str = "override_allergy_prescription";
const ANNOTATE_PRESCRIPTION_ACTION: &str = "annotate_prescription";
const TRANSMITTED_STATUS: &str = "transmitted";
const ACTIVE_STATUS: &str = "active";
const PREGNANCY_FLAG: &str = "pregnancy";

const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const SIGN_NOTE: Access = Access {
    permission: Permission::NoteSign,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrescriptionError {
    UnknownChart,
    ImportedChart,
    UnknownPrescription,
    UnknownOffice,
    UnknownProvider,
    EmptyDrugName,
    EmptyStrength,
    EmptyDirections,
    EmptyQuantity,
    NegativeRefills,
    EmptyAnnotation,
    AllergyConflict { alerts: Vec<AllergyAlert> },
    PregnancyRiskUnacknowledged { warning: PregnancyWarning },
    Database(String),
}

impl From<rusqlite::Error> for PrescriptionError {
    fn from(failure: rusqlite::Error) -> Self {
        PrescriptionError::Database(failure.to_string())
    }
}

impl From<PrescriptionError> for CommandError {
    fn from(failure: PrescriptionError) -> Self {
        match failure {
            PrescriptionError::Database(message) => {
                CommandError::Database(rusqlite::Error::InvalidParameterName(message))
            }
            other => CommandError::Prescription(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionSafety {
    pub allergy_alerts: Vec<AllergyAlert>,
    pub pregnancy_warning: Option<PregnancyWarning>,
    pub pregnancy_category: Option<PregnancyCategory>,
    pub dea_schedule: Option<DeaSchedule>,
    pub requires_allergy_override: bool,
    pub requires_pregnancy_acknowledgment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPrescription<'a> {
    pub chart_id: &'a str,
    pub prescriber_provider_id: Option<&'a str>,
    pub office_id: Option<&'a str>,
    pub drug_name: &'a str,
    pub strength: &'a str,
    pub directions: &'a str,
    pub quantity: &'a str,
    pub refills: i64,
    pub dea_schedule: Option<DeaSchedule>,
    pub pregnancy_category: Option<PregnancyCategory>,
    pub allergy_override_reason: Option<&'a str>,
    pub pregnancy_warning_acknowledged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionAnnotation {
    pub id: String,
    pub prescription_id: String,
    pub note: String,
    pub annotated_by_user_id: String,
    pub annotated_by_name: String,
    pub annotated_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrescriptionRecord {
    pub id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub office_id: String,
    pub prescriber_provider_id: String,
    pub prescriber_name: String,
    pub prescribed_by_user_id: String,
    pub prescribed_by_name: String,
    pub drug_name: String,
    pub strength: String,
    pub directions: String,
    pub quantity: String,
    pub refills: i64,
    pub dea_schedule: Option<DeaSchedule>,
    pub pregnancy_category: Option<PregnancyCategory>,
    pub status: String,
    pub written_on: NaiveDate,
    pub signed_at: NaiveDateTime,
    pub allergy_override_allergen: Option<String>,
    pub allergy_override_reaction: Option<String>,
    pub allergy_override_reason: Option<String>,
    pub pregnancy_warning_acknowledged: bool,
    pub pregnancy_warning_text: Option<String>,
    pub annotations: Vec<PrescriptionAnnotation>,
}

struct StoredAllergy {
    allergen: String,
    reaction: Option<String>,
}

fn active_allergies(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<StoredAllergy>> {
    let mut statement = db.conn().prepare(
        "SELECT allergen, reaction FROM allergy \
         WHERE chart_id = ?1 AND status = ?2 \
         ORDER BY lower(allergen), id",
    )?;
    statement
        .query_map(params![chart_id, ACTIVE_STATUS], |row| {
            Ok(StoredAllergy {
                allergen: row.get(0)?,
                reaction: row.get(1)?,
            })
        })?
        .collect()
}

fn has_active_pregnancy(db: &Db, chart_id: &str) -> rusqlite::Result<bool> {
    Ok(db
        .conn()
        .query_row(
            "SELECT 1 FROM risk_flag \
             WHERE chart_id = ?1 AND flag = ?2 AND status = ?3",
            params![chart_id, PREGNANCY_FLAG, ACTIVE_STATUS],
            |_| Ok(1),
        )
        .optional()?
        .is_some())
}

fn evaluate_safety(
    db: &Db,
    chart_id: &str,
    drug_name: &str,
    explicit_pregnancy_category: Option<PregnancyCategory>,
    explicit_dea_schedule: Option<DeaSchedule>,
) -> rusqlite::Result<PrescriptionSafety> {
    let allergies = active_allergies(db, chart_id)?;
    let allergy_refs: Vec<AllergyRecord<'_>> = allergies
        .iter()
        .map(|entry| AllergyRecord {
            allergen: &entry.allergen,
            reaction: entry.reaction.as_deref(),
        })
        .collect();
    let allergy_alerts = prescribing::matching_allergy_alerts(drug_name, &allergy_refs);
    let pregnant = has_active_pregnancy(db, chart_id)?;
    let (pregnancy_category, pregnancy_warning) =
        prescribing::evaluate_pregnancy_risk(drug_name, explicit_pregnancy_category, pregnant);
    let dea_schedule = prescribing::effective_dea_schedule(drug_name, explicit_dea_schedule);
    let requires_allergy_override = !allergy_alerts.is_empty();
    let requires_pregnancy_acknowledgment = pregnancy_warning.is_some();
    Ok(PrescriptionSafety {
        allergy_alerts,
        pregnancy_warning,
        pregnancy_category,
        dea_schedule,
        requires_allergy_override,
        requires_pregnancy_acknowledgment,
    })
}

pub fn check_safety(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    drug_name: &str,
    explicit_pregnancy_category: Option<PregnancyCategory>,
    explicit_dea_schedule: Option<DeaSchedule>,
) -> Result<PrescriptionSafety, CommandError> {
    commands::read(
        db,
        reader,
        CHECK_SAFETY_ACTION,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| -> Result<PrescriptionSafety, CommandError> {
            if clinical::patient_of_chart(db, chart_id)?.is_none() {
                return Err(PrescriptionError::UnknownChart.into());
            }
            Ok(evaluate_safety(
                db,
                chart_id,
                drug_name,
                explicit_pregnancy_category,
                explicit_dea_schedule,
            )?)
        },
    )
}

fn chart_office_id(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn office_exists(db: &Db, office_id: &str) -> rusqlite::Result<bool> {
    Ok(db
        .conn()
        .query_row("SELECT 1 FROM office WHERE id = ?1", [office_id], |_| Ok(1))
        .optional()?
        .is_some())
}

fn provider_exists(db: &Db, provider_id: &str) -> rusqlite::Result<bool> {
    Ok(db
        .conn()
        .query_row(
            "SELECT 1 FROM provider WHERE id = ?1",
            [provider_id],
            |_| Ok(1),
        )
        .optional()?
        .is_some())
}

fn resolve_office(
    db: &Db,
    patient_id: &str,
    requested: Option<&str>,
) -> Result<String, CommandError> {
    match requested {
        Some(office_id) => {
            if office_exists(db, office_id)? {
                Ok(office_id.to_string())
            } else {
                Err(PrescriptionError::UnknownOffice.into())
            }
        }
        None => {
            chart_office_id(db, patient_id)?.ok_or_else(|| PrescriptionError::UnknownOffice.into())
        }
    }
}

fn resolve_prescriber(
    db: &Db,
    user_id: &str,
    office_id: &str,
    written_on: NaiveDate,
    requested: Option<&str>,
) -> Result<String, CommandError> {
    if let Some(provider_id) = requested {
        if provider_exists(db, provider_id)? {
            return Ok(provider_id.to_string());
        }
        return Err(PrescriptionError::UnknownProvider.into());
    }
    if let Some(linked) = organization::provider_for_user(db, user_id, office_id, written_on)? {
        return Ok(linked.id);
    }
    if let Some(id) = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE user_id = ?1",
            [user_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    Err(PrescriptionError::UnknownProvider.into())
}

fn require_non_empty(value: &str, error: PrescriptionError) -> Result<&str, CommandError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(error.into())
    } else {
        Ok(trimmed)
    }
}

fn next_position(db: &Db, table: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        &format!("SELECT COALESCE(MAX(position), 0) + 1 FROM {table}"),
        [],
        |row| row.get(0),
    )
}

fn execute_write_prescription(
    db: &Db,
    request: &CommandRequest,
    command: &Command,
    input: &NewPrescription,
) -> Result<String, CommandError> {
    let owner = clinical::writable_chart(db, input.chart_id).map_err(|failure| match failure {
        ClinicalError::UnknownChart => CommandError::Prescription(PrescriptionError::UnknownChart),
        ClinicalError::ImportedChartIsReadOnly => {
            CommandError::Prescription(PrescriptionError::ImportedChart)
        }
        other => CommandError::Clinical(other),
    })?;
    let office_id = resolve_office(db, &owner.patient_id, input.office_id)?;
    let written_on = local_time::local_today(db, &office_id)?;
    let prescriber_provider_id = resolve_prescriber(
        db,
        request.user_id,
        &office_id,
        written_on,
        input.prescriber_provider_id,
    )?;
    let drug_name = require_non_empty(input.drug_name, PrescriptionError::EmptyDrugName)?;
    let strength = require_non_empty(input.strength, PrescriptionError::EmptyStrength)?;
    let directions = require_non_empty(input.directions, PrescriptionError::EmptyDirections)?;
    let quantity = require_non_empty(input.quantity, PrescriptionError::EmptyQuantity)?;
    if input.refills < 0 {
        return Err(PrescriptionError::NegativeRefills.into());
    }
    let safety = evaluate_safety(
        db,
        input.chart_id,
        drug_name,
        input.pregnancy_category,
        input.dea_schedule,
    )?;
    let override_reason = input
        .allergy_override_reason
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let (override_allergen, override_reaction, stored_override_reason) =
        if !safety.allergy_alerts.is_empty() {
            let Some(reason) = override_reason else {
                return Err(PrescriptionError::AllergyConflict {
                    alerts: safety.allergy_alerts,
                }
                .into());
            };
            let allergens = safety
                .allergy_alerts
                .iter()
                .map(|alert| alert.allergen.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            let reactions = safety
                .allergy_alerts
                .iter()
                .filter_map(|alert| alert.reaction.as_deref())
                .collect::<Vec<_>>()
                .join("; ");
            let stored_reaction = if reactions.is_empty() {
                None
            } else {
                Some(reactions)
            };
            (Some(allergens), stored_reaction, Some(reason))
        } else {
            (None, None, None)
        };
    let (pregnancy_acknowledged, pregnancy_warning_text) = match &safety.pregnancy_warning {
        Some(warning) => {
            if !input.pregnancy_warning_acknowledged {
                return Err(PrescriptionError::PregnancyRiskUnacknowledged {
                    warning: warning.clone(),
                }
                .into());
            }
            (1_i64, Some(warning.message.as_str()))
        }
        None => (0_i64, None),
    };
    let id = new_ulid(db)?;
    let position = next_position(db, PRESCRIPTION_TABLE)?;
    let signed_at = db.now_utc();
    db.conn().execute(
        "INSERT INTO prescription ( \
            id, position, chart_id, patient_id, office_id, prescriber_provider_id, \
            prescribed_by_user_id, drug_name, strength, directions, quantity, refills, \
            dea_schedule, pregnancy_category, status, written_on, signed_at, \
            allergy_override_allergen, allergy_override_reaction, allergy_override_reason, \
            pregnancy_warning_acknowledged, pregnancy_warning_text, command_id \
         ) VALUES ( \
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
            ?18, ?19, ?20, ?21, ?22, ?23 \
         )",
        params![
            id,
            position,
            input.chart_id,
            owner.patient_id,
            office_id,
            prescriber_provider_id,
            request.user_id,
            drug_name,
            strength,
            directions,
            quantity,
            input.refills,
            safety.dea_schedule.map(DeaSchedule::as_str),
            safety.pregnancy_category.map(PregnancyCategory::as_str),
            TRANSMITTED_STATUS,
            SqlDate(written_on),
            SqlInstant(signed_at),
            override_allergen,
            override_reaction,
            stored_override_reason,
            pregnancy_acknowledged,
            pregnancy_warning_text,
            command.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        WRITE_PRESCRIPTION_ACTION,
        PRESCRIPTION_TABLE,
        &id,
        Some(&owner.patient_id),
        command,
    )?;
    if stored_override_reason.is_some() {
        commands::audit_success(
            db,
            request,
            OVERRIDE_ALLERGY_ACTION,
            PRESCRIPTION_TABLE,
            &id,
            Some(&owner.patient_id),
            command,
        )?;
    }
    Ok(id)
}

pub fn write_prescription(
    db: &Db,
    request: &CommandRequest,
    input: &NewPrescription,
) -> Result<PrescriptionRecord, CommandError> {
    let patient_id = clinical::patient_of_chart(db, input.chart_id)?;
    let id = commands::run_refusable_all(
        db,
        WRITE_PRESCRIPTION_ACTION,
        request,
        &[SIGN_NOTE, RECORD_CHART],
        patient_id.as_deref(),
        |db, command| execute_write_prescription(db, request, command, input),
    )?;
    load_prescription_by_id(db, &id)?.ok_or_else(|| PrescriptionError::UnknownPrescription.into())
}

fn execute_annotate_prescription(
    db: &Db,
    request: &CommandRequest,
    command: &Command,
    chart_id: &str,
    prescription_id: &str,
    note: &str,
) -> Result<String, CommandError> {
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT patient_id FROM prescription WHERE id = ?1 AND chart_id = ?2",
            params![prescription_id, chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(PrescriptionError::UnknownPrescription)?;
    let note = require_non_empty(note, PrescriptionError::EmptyAnnotation)?;
    let id = new_ulid(db)?;
    let position = next_position(db, PRESCRIPTION_ANNOTATION_TABLE)?;
    let annotated_at = db.now_utc();
    db.conn().execute(
        "INSERT INTO prescription_annotation ( \
            id, prescription_id, position, note, annotated_by_user_id, annotated_at, command_id \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            prescription_id,
            position,
            note,
            request.user_id,
            SqlInstant(annotated_at),
            command.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        ANNOTATE_PRESCRIPTION_ACTION,
        PRESCRIPTION_ANNOTATION_TABLE,
        &id,
        Some(&patient_id),
        command,
    )?;
    Ok(id)
}

pub fn annotate_prescription(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    prescription_id: &str,
    note: &str,
) -> Result<PrescriptionAnnotation, CommandError> {
    let patient_id = clinical::patient_of_chart(db, chart_id)?;
    let id = commands::run_refusable(
        db,
        ANNOTATE_PRESCRIPTION_ACTION,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command| {
            execute_annotate_prescription(db, request, command, chart_id, prescription_id, note)
        },
    )?;
    load_annotation_by_id(db, &id)?.ok_or_else(|| PrescriptionError::UnknownPrescription.into())
}

fn load_annotation_by_id(
    db: &Db,
    annotation_id: &str,
) -> rusqlite::Result<Option<PrescriptionAnnotation>> {
    db.conn()
        .query_row(
            "SELECT annotation.id, annotation.prescription_id, annotation.note, \
                    annotation.annotated_by_user_id, user.name, annotation.annotated_at \
             FROM prescription_annotation AS annotation \
             JOIN user ON user.id = annotation.annotated_by_user_id \
             WHERE annotation.id = ?1",
            [annotation_id],
            |row| {
                Ok(PrescriptionAnnotation {
                    id: row.get(0)?,
                    prescription_id: row.get(1)?,
                    note: row.get(2)?,
                    annotated_by_user_id: row.get(3)?,
                    annotated_by_name: row.get(4)?,
                    annotated_at: row.get::<_, SqlInstant>(5)?.0,
                })
            },
        )
        .optional()
}

fn annotations_for_chart(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<BTreeMap<String, Vec<PrescriptionAnnotation>>> {
    let mut statement = db.conn().prepare(
        "SELECT annotation.id, annotation.prescription_id, annotation.note, \
                annotation.annotated_by_user_id, user.name, annotation.annotated_at \
         FROM prescription_annotation AS annotation \
         JOIN prescription ON prescription.id = annotation.prescription_id \
         JOIN user ON user.id = annotation.annotated_by_user_id \
         WHERE prescription.chart_id = ?1 \
         ORDER BY annotation.position ASC",
    )?;
    let rows: Vec<PrescriptionAnnotation> = statement
        .query_map([chart_id], |row| {
            Ok(PrescriptionAnnotation {
                id: row.get(0)?,
                prescription_id: row.get(1)?,
                note: row.get(2)?,
                annotated_by_user_id: row.get(3)?,
                annotated_by_name: row.get(4)?,
                annotated_at: row.get::<_, SqlInstant>(5)?.0,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut grouped: BTreeMap<String, Vec<PrescriptionAnnotation>> = BTreeMap::new();
    for annotation in rows {
        grouped
            .entry(annotation.prescription_id.clone())
            .or_default()
            .push(annotation);
    }
    Ok(grouped)
}

fn row_to_prescription(
    row: &rusqlite::Row<'_>,
    annotations: Vec<PrescriptionAnnotation>,
) -> rusqlite::Result<PrescriptionRecord> {
    let dea_text: Option<String> = row.get(12)?;
    let preg_text: Option<String> = row.get(13)?;
    Ok(PrescriptionRecord {
        id: row.get(0)?,
        chart_id: row.get(1)?,
        patient_id: row.get(2)?,
        office_id: row.get(3)?,
        prescriber_provider_id: row.get(4)?,
        prescriber_name: row.get(5)?,
        prescribed_by_user_id: row.get(6)?,
        prescribed_by_name: row.get(7)?,
        drug_name: row.get(8)?,
        strength: row.get(9)?,
        directions: row.get(10)?,
        quantity: row.get(11)?,
        refills: row.get(14)?,
        dea_schedule: dea_text.as_deref().and_then(DeaSchedule::parse),
        pregnancy_category: preg_text.as_deref().and_then(PregnancyCategory::parse),
        status: row.get(15)?,
        written_on: row.get::<_, SqlDate>(16)?.0,
        signed_at: row.get::<_, SqlInstant>(17)?.0,
        allergy_override_allergen: row.get(18)?,
        allergy_override_reaction: row.get(19)?,
        allergy_override_reason: row.get(20)?,
        pregnancy_warning_acknowledged: row.get::<_, i64>(21)? != 0,
        pregnancy_warning_text: row.get(22)?,
        annotations,
    })
}

fn load_prescription_by_id(
    db: &Db,
    prescription_id: &str,
) -> rusqlite::Result<Option<PrescriptionRecord>> {
    let annotations = db
        .conn()
        .prepare(
            "SELECT annotation.id, annotation.prescription_id, annotation.note, \
                    annotation.annotated_by_user_id, user.name, annotation.annotated_at \
             FROM prescription_annotation AS annotation \
             JOIN user ON user.id = annotation.annotated_by_user_id \
             WHERE annotation.prescription_id = ?1 \
             ORDER BY annotation.position ASC",
        )?
        .query_map([prescription_id], |row| {
            Ok(PrescriptionAnnotation {
                id: row.get(0)?,
                prescription_id: row.get(1)?,
                note: row.get(2)?,
                annotated_by_user_id: row.get(3)?,
                annotated_by_name: row.get(4)?,
                annotated_at: row.get::<_, SqlInstant>(5)?.0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    db.conn()
        .query_row(
            "SELECT p.id, p.chart_id, p.patient_id, p.office_id, \
                    p.prescriber_provider_id, provider.name, \
                    p.prescribed_by_user_id, user.name, \
                    p.drug_name, p.strength, p.directions, p.quantity, \
                    p.dea_schedule, p.pregnancy_category, p.refills, p.status, \
                    p.written_on, p.signed_at, \
                    p.allergy_override_allergen, p.allergy_override_reaction, p.allergy_override_reason, \
                    p.pregnancy_warning_acknowledged, p.pregnancy_warning_text \
             FROM prescription AS p \
             JOIN provider ON provider.id = p.prescriber_provider_id \
             JOIN user ON user.id = p.prescribed_by_user_id \
             WHERE p.id = ?1",
            [prescription_id],
            |row| row_to_prescription(row, annotations.clone()),
        )
        .optional()
}

pub fn list_prescriptions(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<PrescriptionRecord>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_PRESCRIPTIONS_ACTION,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| -> Result<Vec<PrescriptionRecord>, CommandError> {
            if clinical::patient_of_chart(db, chart_id)?.is_none() {
                return Err(PrescriptionError::UnknownChart.into());
            }
            let mut annotations = annotations_for_chart(db, chart_id)?;
            let mut statement = db.conn().prepare(
                "SELECT p.id, p.chart_id, p.patient_id, p.office_id, \
                        p.prescriber_provider_id, provider.name, \
                        p.prescribed_by_user_id, user.name, \
                        p.drug_name, p.strength, p.directions, p.quantity, \
                        p.dea_schedule, p.pregnancy_category, p.refills, p.status, \
                        p.written_on, p.signed_at, \
                        p.allergy_override_allergen, p.allergy_override_reaction, p.allergy_override_reason, \
                        p.pregnancy_warning_acknowledged, p.pregnancy_warning_text \
                 FROM prescription AS p \
                 JOIN provider ON provider.id = p.prescriber_provider_id \
                 JOIN user ON user.id = p.prescribed_by_user_id \
                 WHERE p.chart_id = ?1 \
                 ORDER BY p.written_on DESC, p.position DESC",
            )?;
            let records = statement
                .query_map([chart_id], |row| {
                    let id: String = row.get(0)?;
                    let attached = annotations.remove(&id).unwrap_or_default();
                    row_to_prescription(row, attached)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(records)
        },
    )
}
