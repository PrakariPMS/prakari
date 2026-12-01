use prakari::dates::{date_text, instant_text};
use prakari::prescribing::{AllergyAlert, DeaSchedule, PregnancyCategory, PregnancyWarning};
use prakari::prescriptions::{PrescriptionAnnotation, PrescriptionRecord, PrescriptionSafety};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CheckPrescriptionRequest {
    pub drug_name: String,
    #[serde(default)]
    pub pregnancy_category: Option<PregnancyCategory>,
    #[serde(default)]
    pub dea_schedule: Option<DeaSchedule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct AllergyAlertPayload {
    pub allergen: String,
    pub reaction: Option<String>,
    pub message: String,
}

impl From<AllergyAlert> for AllergyAlertPayload {
    fn from(alert: AllergyAlert) -> Self {
        AllergyAlertPayload {
            allergen: alert.allergen,
            reaction: alert.reaction,
            message: alert.message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PregnancyWarningPayload {
    pub category: PregnancyCategory,
    pub message: String,
}

impl From<PregnancyWarning> for PregnancyWarningPayload {
    fn from(warning: PregnancyWarning) -> Self {
        PregnancyWarningPayload {
            category: warning.category,
            message: warning.message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PrescriptionSafetyPayload {
    pub allergy_alerts: Vec<AllergyAlertPayload>,
    pub pregnancy_warning: Option<PregnancyWarningPayload>,
    pub pregnancy_category: Option<PregnancyCategory>,
    pub dea_schedule: Option<DeaSchedule>,
    pub requires_allergy_override: bool,
    pub requires_pregnancy_acknowledgment: bool,
}

impl From<PrescriptionSafety> for PrescriptionSafetyPayload {
    fn from(safety: PrescriptionSafety) -> Self {
        PrescriptionSafetyPayload {
            allergy_alerts: safety
                .allergy_alerts
                .into_iter()
                .map(AllergyAlertPayload::from)
                .collect(),
            pregnancy_warning: safety.pregnancy_warning.map(PregnancyWarningPayload::from),
            pregnancy_category: safety.pregnancy_category,
            dea_schedule: safety.dea_schedule,
            requires_allergy_override: safety.requires_allergy_override,
            requires_pregnancy_acknowledgment: safety.requires_pregnancy_acknowledgment,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct WritePrescriptionRequest {
    pub idempotency_key: String,
    pub drug_name: String,
    pub strength: String,
    pub directions: String,
    pub quantity: String,
    #[serde(default)]
    pub refills: i64,
    #[serde(default)]
    pub dea_schedule: Option<DeaSchedule>,
    #[serde(default)]
    pub pregnancy_category: Option<PregnancyCategory>,
    #[serde(default)]
    pub prescriber_provider_id: Option<String>,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub allergy_override_reason: Option<String>,
    #[serde(default)]
    pub pregnancy_warning_acknowledged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AnnotatePrescriptionRequest {
    pub idempotency_key: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PrescriptionAnnotationPayload {
    pub id: String,
    pub prescription_id: String,
    pub note: String,
    pub annotated_by_user_id: String,
    pub annotated_by_name: String,
    pub annotated_at: String,
}

impl From<PrescriptionAnnotation> for PrescriptionAnnotationPayload {
    fn from(annotation: PrescriptionAnnotation) -> Self {
        PrescriptionAnnotationPayload {
            id: annotation.id,
            prescription_id: annotation.prescription_id,
            note: annotation.note,
            annotated_by_user_id: annotation.annotated_by_user_id,
            annotated_by_name: annotation.annotated_by_name,
            annotated_at: instant_text(annotation.annotated_at),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PrescriptionPayload {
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
    pub written_on: String,
    pub signed_at: String,
    pub allergy_override_allergen: Option<String>,
    pub allergy_override_reaction: Option<String>,
    pub allergy_override_reason: Option<String>,
    pub pregnancy_warning_acknowledged: bool,
    pub pregnancy_warning_text: Option<String>,
    pub annotations: Vec<PrescriptionAnnotationPayload>,
}

impl From<PrescriptionRecord> for PrescriptionPayload {
    fn from(record: PrescriptionRecord) -> Self {
        PrescriptionPayload {
            id: record.id,
            chart_id: record.chart_id,
            patient_id: record.patient_id,
            office_id: record.office_id,
            prescriber_provider_id: record.prescriber_provider_id,
            prescriber_name: record.prescriber_name,
            prescribed_by_user_id: record.prescribed_by_user_id,
            prescribed_by_name: record.prescribed_by_name,
            drug_name: record.drug_name,
            strength: record.strength,
            directions: record.directions,
            quantity: record.quantity,
            refills: record.refills,
            dea_schedule: record.dea_schedule,
            pregnancy_category: record.pregnancy_category,
            status: record.status,
            written_on: date_text(record.written_on),
            signed_at: instant_text(record.signed_at),
            allergy_override_allergen: record.allergy_override_allergen,
            allergy_override_reaction: record.allergy_override_reaction,
            allergy_override_reason: record.allergy_override_reason,
            pregnancy_warning_acknowledged: record.pregnancy_warning_acknowledged,
            pregnancy_warning_text: record.pregnancy_warning_text,
            annotations: record
                .annotations
                .into_iter()
                .map(PrescriptionAnnotationPayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct AllergyConflictPayload {
    pub error: String,
    pub message: String,
    pub alerts: Vec<AllergyAlertPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PregnancyRiskConflictPayload {
    pub error: String,
    pub message: String,
    pub warning: PregnancyWarningPayload,
}
