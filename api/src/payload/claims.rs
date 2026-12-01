use super::{BasisPayload, CoverageOrdinalPayload, PlanKindPayload};
use prakari::claims::{
    AttachableDocument, ClaimAction, ClaimAttachment, ClaimCard, ClaimCreated, ClaimKind,
    EobPosted, HeldPayment, ImportedClaimCard, PatientClaims, PredeterminationMismatch, Problem,
    RecoupmentPosted,
};
use prakari::dates::date_text;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateClaimRequest {
    pub idempotency_key: String,
    pub coverage_id: String,
    pub procedure_ids: Vec<String>,
    #[serde(default)]
    #[ts(optional)]
    pub document_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PredeterminationMismatchPayload {
    pub procedure_id: String,
    pub field: String,
    pub approved: String,
    pub completed: String,
    pub message: String,
}

impl From<PredeterminationMismatch> for PredeterminationMismatchPayload {
    fn from(mismatch: PredeterminationMismatch) -> Self {
        PredeterminationMismatchPayload {
            procedure_id: mismatch.procedure_id,
            field: mismatch.field.as_str().to_string(),
            approved: mismatch.approved,
            completed: mismatch.completed,
            message: mismatch.message,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimCreatedPayload {
    pub claim_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub predetermination_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub predetermination_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub predetermination_warnings: Option<Vec<PredeterminationMismatchPayload>>,
}

impl From<ClaimCreated> for ClaimCreatedPayload {
    fn from(created: ClaimCreated) -> Self {
        let warnings: Vec<PredeterminationMismatchPayload> = created
            .predetermination_warnings
            .into_iter()
            .map(Into::into)
            .collect();
        ClaimCreatedPayload {
            claim_id: created.claim_id,
            predetermination_id: created.predetermination_id,
            predetermination_number: created.predetermination_number,
            predetermination_warnings: (!warnings.is_empty()).then_some(warnings),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ClaimActionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AttachClaimDocumentsRequest {
    pub idempotency_key: String,
    pub document_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RejectClaimRequest {
    pub idempotency_key: String,
    pub code: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct DenyClaimRequest {
    pub idempotency_key: String,
    pub code: String,
    pub text: String,
    pub appeal_due_on: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SubmitClaimRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimEventPayload {
    pub event_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum InsurerMethodPayload {
    Check,
    Eft,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct EobLineRequest {
    pub procedure_id: String,
    pub allowed_cents: i64,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub open_cents: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason_codes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PostEobRequest {
    pub idempotency_key: String,
    pub office_id: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub method: Option<InsurerMethodPayload>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub from_receipt_id: Option<String>,
    pub lines: Vec<EobLineRequest>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub confirmed_displaced_cents: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub balance_billing_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EobDisplacesPayload {
    pub error: String,
    pub message: String,
    pub displaced_cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BalanceBillingBlockedPayload {
    pub error: String,
    pub message: String,
    pub code: String,
    pub contracted_allowed_cents: i64,
    pub attempted_cents: i64,
    pub overridable: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EobPostedPayload {
    pub receipt_id: Option<String>,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub displaced_cents: i64,
}

impl From<EobPosted> for EobPostedPayload {
    fn from(posted: EobPosted) -> Self {
        EobPostedPayload {
            receipt_id: posted.receipt_id,
            write_off_cents: posted.write_off_cents,
            paid_cents: posted.paid_cents,
            patient_cents: posted.patient_cents,
            displaced_cents: posted.displaced_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecoupmentRequest {
    pub idempotency_key: String,
    pub procedure_id: String,
    pub amount_cents: i64,
    pub method: InsurerMethodPayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason_code: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RecoupmentPostedPayload {
    pub recoupment_id: String,
    pub entry_id: String,
}

impl From<RecoupmentPosted> for RecoupmentPostedPayload {
    fn from(posted: RecoupmentPosted) -> Self {
        RecoupmentPostedPayload {
            recoupment_id: posted.recoupment_id,
            entry_id: posted.entry_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UnpostPaymentRequest {
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UnpostedPaymentPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClaimActionPayload {
    Submit,
    Attach,
    Reject,
    Deny,
    PostEob,
    Replace,
    Close,
    Discard,
    UnpostPayment,
}

impl From<ClaimAction> for ClaimActionPayload {
    fn from(action: ClaimAction) -> Self {
        match action {
            ClaimAction::Submit => ClaimActionPayload::Submit,
            ClaimAction::Attach => ClaimActionPayload::Attach,
            ClaimAction::Reject => ClaimActionPayload::Reject,
            ClaimAction::Deny => ClaimActionPayload::Deny,
            ClaimAction::PostEob => ClaimActionPayload::PostEob,
            ClaimAction::Replace => ClaimActionPayload::Replace,
            ClaimAction::Close => ClaimActionPayload::Close,
            ClaimAction::Discard => ClaimActionPayload::Discard,
            ClaimAction::UnpostPayment => ClaimActionPayload::UnpostPayment,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKindPayload {
    Ffs,
    Encounter,
}

impl From<ClaimKind> for ClaimKindPayload {
    fn from(kind: ClaimKind) -> Self {
        match kind {
            ClaimKind::Ffs => ClaimKindPayload::Ffs,
            ClaimKind::Encounter => ClaimKindPayload::Encounter,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimCoveragePayload {
    pub coverage_id: String,
    pub ordinal: String,
    pub carrier: String,
    pub plan: String,
    pub plan_kind: PlanKindPayload,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub effective_from: String,
    pub effective_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UnclaimedProcedurePayload {
    pub procedure_id: String,
    pub code: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region: Option<String>,
    pub provider: String,
    pub fee_cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UnclaimedDayPayload {
    pub service_date: String,
    pub procedures: Vec<UnclaimedProcedurePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimBillingPayload {
    pub billing_npi: Option<String>,
    pub tax_id: Option<String>,
    pub place_of_service: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimIdentifiersPayload {
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub subscriber: String,
    pub relationship: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimEobLinePayload {
    pub allowed: i64,
    pub write_off: i64,
    pub paid: i64,
    pub patient: i64,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimLinePayload {
    pub line_number: i64,
    pub procedure_id: String,
    pub code: String,
    pub service_date: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region: Option<String>,
    pub provider: String,
    pub npi: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub in_network: bool,
    pub billed_cents: Option<i64>,
    pub held_write_off_cents: Option<i64>,
    pub expected_cents: Option<i64>,
    pub expected_basis: BasisPayload,
    pub open_cents: i64,
    pub recoupable_cents: i64,
    pub eob: Option<ClaimEobLinePayload>,
    pub clinical_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimRefusalPayload {
    pub kind: String,
    pub code: String,
    pub text: String,
    pub appeal_due_on: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AttachableDocumentPayload {
    pub document_id: String,
    pub kind: String,
    pub teeth: Vec<String>,
    pub procedure_code: Option<String>,
    pub acquired_on: Option<String>,
}

impl From<AttachableDocument> for AttachableDocumentPayload {
    fn from(document: AttachableDocument) -> Self {
        AttachableDocumentPayload {
            document_id: document.document_id,
            kind: document.kind,
            teeth: document.teeth,
            procedure_code: document.procedure_code,
            acquired_on: document.acquired_on.map(date_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimAttachmentPayload {
    pub document_id: String,
    pub kind: String,
    pub teeth: Vec<String>,
    pub acquired_on: Option<String>,
    pub sent: bool,
    pub sent_at: Option<String>,
}

impl From<ClaimAttachment> for ClaimAttachmentPayload {
    fn from(attachment: ClaimAttachment) -> Self {
        ClaimAttachmentPayload {
            document_id: attachment.document_id,
            kind: attachment.kind,
            teeth: attachment.teeth,
            acquired_on: attachment.acquired_on.map(date_text),
            sent: attachment.sent,
            sent_at: attachment.sent_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimPayload {
    pub claim_id: String,
    pub claim_kind: ClaimKindPayload,
    pub status: String,
    pub coverage_ordinal: CoverageOrdinalPayload,
    pub carrier: String,
    pub plan: String,
    pub submitted_at: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub billing: ClaimBillingPayload,
    pub identifiers: ClaimIdentifiersPayload,
    pub lines: Vec<ClaimLinePayload>,
    pub problems: Vec<ClaimProblemPayload>,
    pub refusal: Option<ClaimRefusalPayload>,
    pub allowed_actions: Vec<ClaimActionPayload>,
    pub follows_claim_id: Option<String>,
    pub replaces_claim_id: Option<String>,
    pub next_carrier: Option<String>,
    pub held_write_off_cents: i64,
    pub refused_on: Option<String>,
    pub attachments: Vec<ClaimAttachmentPayload>,
    pub held_payments: Vec<HeldPaymentPayload>,
    pub predetermination_id: Option<String>,
    pub predetermination_number: Option<String>,
    pub predetermination_warnings: Vec<PredeterminationMismatchPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct HeldPaymentPayload {
    pub receipt_id: String,
    pub received_on: String,
    pub method: String,
    pub remainder_cents: i64,
}

impl From<HeldPayment> for HeldPaymentPayload {
    fn from(held: HeldPayment) -> Self {
        HeldPaymentPayload {
            receipt_id: held.receipt_id,
            received_on: date_text(held.received_on),
            method: held.method,
            remainder_cents: held.remainder_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClaimProblemPayload {
    pub code: String,
    pub severity: String,
    pub line_number: Option<i64>,
    pub procedure_id: Option<String>,
    pub field: Option<String>,
    pub message: String,
    pub suggested_codes: Vec<String>,
}

impl From<Problem> for ClaimProblemPayload {
    fn from(problem: Problem) -> Self {
        ClaimProblemPayload {
            code: problem.code.as_str().to_string(),
            severity: problem.severity.as_str().to_string(),
            line_number: problem.line_number,
            procedure_id: problem.procedure_id,
            field: problem.field.map(|field| field.as_str().to_string()),
            message: problem.message,
            suggested_codes: problem.suggested_codes,
        }
    }
}

impl From<ClaimCard> for ClaimPayload {
    fn from(card: ClaimCard) -> Self {
        ClaimPayload {
            claim_id: card.claim_id,
            claim_kind: card.claim_kind.into(),
            status: card.status,
            coverage_ordinal: card.coverage_ordinal.into(),
            carrier: card.carrier,
            plan: card.plan,
            submitted_at: card.submitted_at,
            fee_cents: card.fee_cents,
            allowed_cents: card.allowed_cents,
            billing: ClaimBillingPayload {
                billing_npi: card.billing.billing_npi,
                tax_id: card.billing.tax_id,
                place_of_service: card.billing.place_of_service,
            },
            identifiers: ClaimIdentifiersPayload {
                member_id: card.identifiers.member_id,
                group_number: card.identifiers.group_number,
                subscriber: card.identifiers.subscriber,
                relationship: card.identifiers.relationship,
            },
            lines: card
                .lines
                .into_iter()
                .map(|line| ClaimLinePayload {
                    line_number: line.line_number,
                    procedure_id: line.procedure_id,
                    code: line.code,
                    service_date: date_text(line.service_date),
                    tooth: line.tooth,
                    surfaces: line.surfaces,
                    region: line.region,
                    provider: line.provider,
                    npi: line.npi,
                    fee_cents: line.fee_cents,
                    allowed_cents: line.allowed_cents,
                    in_network: line.in_network,
                    billed_cents: line.billed_cents,
                    held_write_off_cents: line.held_write_off_cents,
                    expected_cents: line.expected_cents,
                    expected_basis: line.expected_basis.into(),
                    open_cents: line.open_cents,
                    recoupable_cents: line.recoupable_cents,
                    eob: line.eob.map(|eob| ClaimEobLinePayload {
                        allowed: eob.allowed_cents,
                        write_off: eob.write_off_cents,
                        paid: eob.paid_cents,
                        patient: eob.patient_cents,
                        reason_codes: eob.reason_codes,
                    }),
                    clinical_warning: line.clinical_warning,
                })
                .collect(),
            problems: card.problems.into_iter().map(Into::into).collect(),
            refusal: card.refusal.map(|refusal| ClaimRefusalPayload {
                kind: refusal.kind,
                code: refusal.code,
                text: refusal.text,
                appeal_due_on: refusal.appeal_due_on,
            }),
            allowed_actions: card.allowed_actions.into_iter().map(Into::into).collect(),
            follows_claim_id: card.follows_claim_id,
            replaces_claim_id: card.replaces_claim_id,
            next_carrier: card.next_carrier,
            held_write_off_cents: card.held_write_off_cents,
            refused_on: card.refused_on.map(date_text),
            attachments: card.attachments.into_iter().map(Into::into).collect(),
            held_payments: card.held_payments.into_iter().map(Into::into).collect(),
            predetermination_id: card.predetermination_id,
            predetermination_number: card.predetermination_number,
            predetermination_warnings: card
                .predetermination_warnings
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ImportedClaimPayload {
    pub id: String,
    pub source_system: String,
    pub source_claim_id: String,
    pub carrier_name: String,
    pub service_date: String,
    pub submitted_on: Option<String>,
    pub status: String,
    pub billed_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub note: Option<String>,
    pub imported_at: String,
}

impl From<ImportedClaimCard> for ImportedClaimPayload {
    fn from(card: ImportedClaimCard) -> Self {
        ImportedClaimPayload {
            id: card.id,
            source_system: card.source_system,
            source_claim_id: card.source_claim_id,
            carrier_name: card.carrier_name,
            service_date: date_text(card.service_date),
            submitted_on: card.submitted_on.map(date_text),
            status: card.status,
            billed_cents: card.billed_cents,
            paid_cents: card.paid_cents,
            patient_cents: card.patient_cents,
            note: card.note,
            imported_at: card.imported_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientClaimsPayload {
    pub coverages: Vec<ClaimCoveragePayload>,
    pub unclaimed: Vec<UnclaimedDayPayload>,
    pub claims: Vec<ClaimPayload>,
    pub historical_claims: Vec<ImportedClaimPayload>,
}

impl From<PatientClaims> for PatientClaimsPayload {
    fn from(view: PatientClaims) -> Self {
        PatientClaimsPayload {
            coverages: view
                .coverages
                .into_iter()
                .map(|coverage| ClaimCoveragePayload {
                    coverage_id: coverage.coverage_id,
                    ordinal: coverage.ordinal,
                    carrier: coverage.carrier,
                    plan: coverage.plan,
                    plan_kind: coverage.plan_kind.into(),
                    member_id: coverage.member_id,
                    group_number: coverage.group_number,
                    effective_from: date_text(coverage.effective_from),
                    effective_to: coverage.effective_to.map(date_text),
                })
                .collect(),
            unclaimed: view
                .unclaimed
                .into_iter()
                .map(|day| UnclaimedDayPayload {
                    service_date: date_text(day.service_date),
                    procedures: day
                        .procedures
                        .into_iter()
                        .map(|procedure| UnclaimedProcedurePayload {
                            procedure_id: procedure.procedure_id,
                            code: procedure.code,
                            tooth: procedure.tooth,
                            surfaces: procedure.surfaces,
                            region: procedure.region,
                            provider: procedure.provider,
                            fee_cents: procedure.fee_cents,
                        })
                        .collect(),
                })
                .collect(),
            claims: view.claims.into_iter().map(Into::into).collect(),
            historical_claims: view.historical_claims.into_iter().map(Into::into).collect(),
        }
    }
}
