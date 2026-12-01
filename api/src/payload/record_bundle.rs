use prakari::dates::date_text;
use prakari::record_bundle::{
    BundleAuditEntry, BundleChartState, BundleClaim, BundleClaimLine, BundleConsent,
    BundleProcedure, BundleRadiograph, BundleRegionState, BundleToothLayer, BundleToothState,
    RecordBundle,
};
use serde::Serialize;
use ts_rs::TS;

use super::{ChartNotePayload, MedicalHistoryAcknowledgmentPayload};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleProcedurePayload {
    pub id: String,
    pub code: String,
    pub description: String,
    pub service_date: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub provider_name: String,
    pub office_id: String,
    pub fee_cents: Option<i64>,
    pub selected: bool,
}

impl From<BundleProcedure> for BundleProcedurePayload {
    fn from(procedure: BundleProcedure) -> Self {
        BundleProcedurePayload {
            id: procedure.id,
            code: procedure.code,
            description: procedure.description,
            service_date: date_text(procedure.service_date),
            tooth: procedure.tooth,
            surfaces: procedure.surfaces,
            region_kind: procedure.region_kind,
            region: procedure.region,
            provider_name: procedure.provider_name,
            office_id: procedure.office_id,
            fee_cents: procedure.fee_cents,
            selected: procedure.selected,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleToothLayerPayload {
    pub kind: String,
    pub legend: String,
    pub label: Option<String>,
    pub surfaces: Vec<String>,
}

impl From<BundleToothLayer> for BundleToothLayerPayload {
    fn from(layer: BundleToothLayer) -> Self {
        BundleToothLayerPayload {
            kind: layer.kind,
            legend: layer.legend,
            label: layer.label,
            surfaces: layer.surfaces,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleToothStatePayload {
    pub tooth: String,
    pub presence: String,
    pub layers: Vec<BundleToothLayerPayload>,
}

impl From<BundleToothState> for BundleToothStatePayload {
    fn from(tooth: BundleToothState) -> Self {
        BundleToothStatePayload {
            tooth: tooth.tooth,
            presence: tooth.presence,
            layers: tooth.layers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleRegionStatePayload {
    pub region_kind: String,
    pub region: Option<String>,
    pub layers: Vec<BundleToothLayerPayload>,
}

impl From<BundleRegionState> for BundleRegionStatePayload {
    fn from(region: BundleRegionState) -> Self {
        BundleRegionStatePayload {
            region_kind: region.region_kind,
            region: region.region,
            layers: region.layers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleChartStatePayload {
    pub as_of: String,
    pub teeth: Vec<BundleToothStatePayload>,
    pub regions: Vec<BundleRegionStatePayload>,
}

impl From<BundleChartState> for BundleChartStatePayload {
    fn from(state: BundleChartState) -> Self {
        BundleChartStatePayload {
            as_of: date_text(state.as_of),
            teeth: state.teeth.into_iter().map(Into::into).collect(),
            regions: state.regions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleRadiographPayload {
    pub id: String,
    pub kind: String,
    pub media_type: String,
    pub relative_path: String,
    pub checksum: String,
    pub teeth: Vec<String>,
    pub procedure_id: Option<String>,
    pub provider_name: Option<String>,
    pub acquired_on: Option<String>,
    pub registered_at: String,
}

impl From<BundleRadiograph> for BundleRadiographPayload {
    fn from(doc: BundleRadiograph) -> Self {
        BundleRadiographPayload {
            id: doc.id,
            kind: doc.kind,
            media_type: doc.media_type,
            relative_path: doc.relative_path,
            checksum: doc.checksum,
            teeth: doc.teeth,
            procedure_id: doc.procedure_id,
            provider_name: doc.provider_name,
            acquired_on: doc.acquired_on.map(date_text),
            registered_at: doc.registered_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleConsentPayload {
    pub id: String,
    pub form_type: String,
    pub status: String,
    pub document_id: Option<String>,
    pub signer_name: Option<String>,
    pub signer_person_id: Option<String>,
    pub refusal_reason: Option<String>,
    pub refusal_note: Option<String>,
    pub signed_on: String,
    pub filed_at: String,
    pub filed_by_name: String,
    pub filed_from: String,
}

impl From<BundleConsent> for BundleConsentPayload {
    fn from(consent: BundleConsent) -> Self {
        BundleConsentPayload {
            id: consent.id,
            form_type: consent.form_type,
            status: consent.status,
            document_id: consent.document_id,
            signer_name: consent.signer_name,
            signer_person_id: consent.signer_person_id,
            refusal_reason: consent.refusal_reason,
            refusal_note: consent.refusal_note,
            signed_on: date_text(consent.signed_on),
            filed_at: consent.filed_at,
            filed_by_name: consent.filed_by_name,
            filed_from: consent.filed_from,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleClaimLinePayload {
    pub line_number: i64,
    pub procedure_id: String,
    pub code: String,
    pub service_date: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider_name: String,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub payer_allowed_cents: Option<i64>,
    pub paid_cents: i64,
    pub write_off_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
}

impl From<BundleClaimLine> for BundleClaimLinePayload {
    fn from(line: BundleClaimLine) -> Self {
        BundleClaimLinePayload {
            line_number: line.line_number,
            procedure_id: line.procedure_id,
            code: line.code,
            service_date: date_text(line.service_date),
            tooth: line.tooth,
            surfaces: line.surfaces,
            provider_name: line.provider_name,
            fee_cents: line.fee_cents,
            allowed_cents: line.allowed_cents,
            payer_allowed_cents: line.payer_allowed_cents,
            paid_cents: line.paid_cents,
            write_off_cents: line.write_off_cents,
            patient_cents: line.patient_cents,
            open_cents: line.open_cents,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleClaimPayload {
    pub claim_id: String,
    pub status: String,
    pub carrier: String,
    pub plan: String,
    pub submitted_at: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub lines: Vec<BundleClaimLinePayload>,
}

impl From<BundleClaim> for BundleClaimPayload {
    fn from(claim: BundleClaim) -> Self {
        BundleClaimPayload {
            claim_id: claim.claim_id,
            status: claim.status,
            carrier: claim.carrier,
            plan: claim.plan,
            submitted_at: claim.submitted_at,
            fee_cents: claim.fee_cents,
            allowed_cents: claim.allowed_cents,
            lines: claim.lines.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BundleAuditEntryPayload {
    pub key: String,
    pub occurred_at: String,
    pub occurred_at_local: String,
    pub user_id: String,
    pub user_name: String,
    pub kind: String,
    pub action: String,
    pub target_table: String,
    pub target_id: String,
    pub outcome: String,
    pub permission: Option<String>,
    pub reason: Option<String>,
    pub field: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl From<BundleAuditEntry> for BundleAuditEntryPayload {
    fn from(entry: BundleAuditEntry) -> Self {
        BundleAuditEntryPayload {
            key: entry.key,
            occurred_at: entry.occurred_at,
            occurred_at_local: entry.occurred_at_local,
            user_id: entry.user_id,
            user_name: entry.user_name,
            kind: entry.kind,
            action: entry.action,
            target_table: entry.target_table,
            target_id: entry.target_id,
            outcome: entry.outcome,
            permission: entry.permission,
            reason: entry.reason,
            field: entry.field,
            before: entry.before,
            after: entry.after,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RecordBundlePayload {
    pub patient_id: String,
    pub patient_name: String,
    pub chart_id: String,
    pub chart_number: Option<String>,
    pub procedure_id: Option<String>,
    pub as_of: String,
    pub reason: String,
    pub pulled_by_user_id: String,
    pub pulled_by_name: String,
    pub pulled_at: String,
    pub procedures: Vec<BundleProcedurePayload>,
    pub chart_state: BundleChartStatePayload,
    pub notes: Vec<ChartNotePayload>,
    pub radiographs: Vec<BundleRadiographPayload>,
    pub consents: Vec<BundleConsentPayload>,
    pub acknowledgments: Vec<MedicalHistoryAcknowledgmentPayload>,
    pub claims: Vec<BundleClaimPayload>,
    pub audit_trail: Vec<BundleAuditEntryPayload>,
}

impl From<RecordBundle> for RecordBundlePayload {
    fn from(bundle: RecordBundle) -> Self {
        RecordBundlePayload {
            patient_id: bundle.patient_id,
            patient_name: bundle.patient_name,
            chart_id: bundle.chart_id,
            chart_number: bundle.chart_number,
            procedure_id: bundle.procedure_id,
            as_of: date_text(bundle.as_of),
            reason: bundle.reason,
            pulled_by_user_id: bundle.pulled_by_user_id,
            pulled_by_name: bundle.pulled_by_name,
            pulled_at: bundle.pulled_at,
            procedures: bundle.procedures.into_iter().map(Into::into).collect(),
            chart_state: bundle.chart_state.into(),
            notes: bundle.notes.into_iter().map(Into::into).collect(),
            radiographs: bundle.radiographs.into_iter().map(Into::into).collect(),
            consents: bundle.consents.into_iter().map(Into::into).collect(),
            acknowledgments: bundle.acknowledgments.into_iter().map(Into::into).collect(),
            claims: bundle.claims.into_iter().map(Into::into).collect(),
            audit_trail: bundle.audit_trail.into_iter().map(Into::into).collect(),
        }
    }
}
