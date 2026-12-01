use super::InsurerMethodPayload;
use prakari::claims::InsurerPaymentMethod;
use prakari::dates::date_text;
use prakari::remittance::{PaymentMethod, ProviderAdjustment};
use prakari::remittance_import::{
    EobLineProposal, Imported, ImportedRemittance, Outcome, Proposal,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ImportRemittanceRequest {
    pub text: String,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RemittanceMethodPayload {
    Check,
    Eft,
    NoPayment,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProviderAdjustmentPayload {
    pub code: String,
    pub reference: Option<String>,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RemittanceEobLinePayload {
    pub procedure_id: String,
    pub code: String,
    pub allowed_cents: i64,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemittanceOutcomePayload {
    Eob {
        claim_id: String,
        carrier: String,
        office_id: String,
        method: InsurerMethodPayload,
        lines: Vec<RemittanceEobLinePayload>,
    },
    Denial {
        claim_id: String,
        carrier: String,
        code: String,
        text: String,
    },
    Predetermination {
        request_id: String,
        coverage_id: String,
        plan_item_ids: Vec<String>,
        number: String,
        approved_cents: i64,
    },
    ByHand {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RemittanceProposalPayload {
    pub control_number: String,
    pub idempotency_key: String,
    pub patient_id: Option<String>,
    pub patient_name: String,
    pub outcome: RemittanceOutcomePayload,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RemittancePayload {
    pub inbox_message_id: String,
    pub trace: String,
    pub payer_name: String,
    pub payer_id: String,
    pub method: RemittanceMethodPayload,
    pub total_cents: i64,
    pub paid_on: String,
    pub provider_adjustments: Vec<ProviderAdjustmentPayload>,
    pub proposals: Vec<RemittanceProposalPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ImportedRemittancesPayload {
    pub remittances: Vec<RemittancePayload>,
}

impl From<PaymentMethod> for RemittanceMethodPayload {
    fn from(method: PaymentMethod) -> Self {
        match method {
            PaymentMethod::Check => RemittanceMethodPayload::Check,
            PaymentMethod::Eft => RemittanceMethodPayload::Eft,
            PaymentMethod::NoPayment => RemittanceMethodPayload::NoPayment,
        }
    }
}

impl From<ProviderAdjustment> for ProviderAdjustmentPayload {
    fn from(adjustment: ProviderAdjustment) -> Self {
        ProviderAdjustmentPayload {
            code: adjustment.code,
            reference: adjustment.reference,
            amount_cents: adjustment.amount_cents,
        }
    }
}

impl From<EobLineProposal> for RemittanceEobLinePayload {
    fn from(line: EobLineProposal) -> Self {
        RemittanceEobLinePayload {
            procedure_id: line.procedure_id,
            code: line.code,
            allowed_cents: line.allowed_cents,
            write_off_cents: line.write_off_cents,
            paid_cents: line.paid_cents,
            patient_cents: line.patient_cents,
            open_cents: line.open_cents,
            reason_codes: line.reason_codes,
        }
    }
}

impl From<Outcome> for RemittanceOutcomePayload {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Eob(eob) => RemittanceOutcomePayload::Eob {
                claim_id: eob.claim_id,
                carrier: eob.carrier,
                office_id: eob.office_id,
                method: match eob.method {
                    InsurerPaymentMethod::Check => InsurerMethodPayload::Check,
                    InsurerPaymentMethod::Eft => InsurerMethodPayload::Eft,
                },
                lines: eob.lines.into_iter().map(Into::into).collect(),
            },
            Outcome::Denial(denial) => RemittanceOutcomePayload::Denial {
                claim_id: denial.claim_id,
                carrier: denial.carrier,
                code: denial.code,
                text: denial.text,
            },
            Outcome::Predetermination(predetermination) => {
                RemittanceOutcomePayload::Predetermination {
                    request_id: predetermination.request_id,
                    coverage_id: predetermination.coverage_id,
                    plan_item_ids: predetermination.plan_item_ids,
                    number: predetermination.number,
                    approved_cents: predetermination.approved_cents,
                }
            }
            Outcome::ByHand { reason } => RemittanceOutcomePayload::ByHand { reason },
        }
    }
}

impl From<Proposal> for RemittanceProposalPayload {
    fn from(proposal: Proposal) -> Self {
        RemittanceProposalPayload {
            control_number: proposal.control_number,
            idempotency_key: proposal.idempotency_key,
            patient_id: proposal.patient_id,
            patient_name: proposal.patient_name,
            outcome: proposal.outcome.into(),
        }
    }
}

impl From<ImportedRemittance> for RemittancePayload {
    fn from(remittance: ImportedRemittance) -> Self {
        RemittancePayload {
            inbox_message_id: remittance.inbox_message_id,
            trace: remittance.trace,
            payer_name: remittance.payer_name,
            payer_id: remittance.payer_id,
            method: remittance.method.into(),
            total_cents: remittance.total_cents,
            paid_on: date_text(remittance.paid_on),
            provider_adjustments: remittance
                .provider_adjustments
                .into_iter()
                .map(Into::into)
                .collect(),
            proposals: remittance.proposals.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Imported> for ImportedRemittancesPayload {
    fn from(imported: Imported) -> Self {
        ImportedRemittancesPayload {
            remittances: imported.remittances.into_iter().map(Into::into).collect(),
        }
    }
}
