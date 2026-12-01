use prakari::dates::date_text;
use prakari::patients::{
    PatientMergeConflict, PatientMergePreview, PatientMergeRedirect, PatientMergeResult,
    PatientMergeSide,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PreviewPatientMergeRequest {
    pub source_patient_id: String,
    pub target_patient_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct MergePatientsRequest {
    pub idempotency_key: String,
    pub source_patient_id: String,
    pub target_patient_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMergeRedirectPayload {
    pub patient_id: String,
    pub display_name: String,
    pub merged_at: String,
    pub reason: String,
}

impl From<PatientMergeRedirect> for PatientMergeRedirectPayload {
    fn from(value: PatientMergeRedirect) -> Self {
        Self {
            patient_id: value.patient_id,
            display_name: value.display_name,
            merged_at: value.merged_at,
            reason: value.reason,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMergeSidePayload {
    pub patient_id: String,
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub record_state: String,
    pub merged_into_patient_id: Option<String>,
    pub balance_cents: i64,
    pub credit_cents: i64,
    pub active_coverages: Vec<String>,
    pub future_appointments_count: u32,
    pub charts_count: u32,
    pub documents_count: u32,
    pub open_claims_count: u32,
    pub open_lab_cases_count: u32,
}

impl From<PatientMergeSide> for PatientMergeSidePayload {
    fn from(side: PatientMergeSide) -> Self {
        Self {
            patient_id: side.patient_id,
            person_id: side.person_id,
            display_name: side.display_name,
            birth_date: side.birth_date.map(date_text),
            mobile_phone: side.mobile_phone,
            email: side.email,
            chart_number: side.chart_number,
            home_office_id: side.home_office_id,
            record_state: side.record_state.as_str().to_string(),
            merged_into_patient_id: side.merged_into_patient_id,
            balance_cents: side.balance_cents,
            credit_cents: side.credit_cents,
            active_coverages: side.active_coverages,
            future_appointments_count: side.future_appointments_count as u32,
            charts_count: side.charts_count as u32,
            documents_count: side.documents_count as u32,
            open_claims_count: side.open_claims_count as u32,
            open_lab_cases_count: side.open_lab_cases_count as u32,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMergeConflictPayload {
    pub code: String,
    pub message: String,
}

impl From<PatientMergeConflict> for PatientMergeConflictPayload {
    fn from(conflict: PatientMergeConflict) -> Self {
        Self {
            code: conflict.code,
            message: conflict.message,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMergePreviewPayload {
    pub source: PatientMergeSidePayload,
    pub target: PatientMergeSidePayload,
    pub can_merge: bool,
    pub blocking_conflicts: Vec<PatientMergeConflictPayload>,
}

impl From<PatientMergePreview> for PatientMergePreviewPayload {
    fn from(preview: PatientMergePreview) -> Self {
        Self {
            source: preview.source.into(),
            target: preview.target.into(),
            can_merge: preview.can_merge,
            blocking_conflicts: preview
                .blocking_conflicts
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMergeResultPayload {
    pub merge_id: String,
    pub source_patient_id: String,
    pub target_patient_id: String,
    pub target_display_name: String,
    pub reason: String,
    pub merged_at: String,
    pub rehomed_appointments: u32,
    pub rehomed_waitlist_entries: u32,
    pub rehomed_patient_recalls: u32,
    pub rehomed_responsible_links: u32,
    pub rehomed_external_identifiers: u32,
    pub linked_charts: u32,
}

impl From<PatientMergeResult> for PatientMergeResultPayload {
    fn from(result: PatientMergeResult) -> Self {
        Self {
            merge_id: result.merge_id,
            source_patient_id: result.source_patient_id,
            target_patient_id: result.target_patient_id,
            target_display_name: result.target_display_name,
            reason: result.reason,
            merged_at: result.merged_at,
            rehomed_appointments: result.rehomed_appointments as u32,
            rehomed_waitlist_entries: result.rehomed_waitlist_entries as u32,
            rehomed_patient_recalls: result.rehomed_patient_recalls as u32,
            rehomed_responsible_links: result.rehomed_responsible_links as u32,
            rehomed_external_identifiers: result.rehomed_external_identifiers as u32,
            linked_charts: result.linked_charts as u32,
        }
    }
}
