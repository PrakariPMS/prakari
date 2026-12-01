use super::BasisPayload;
use prakari::dates::date_text;
use prakari::journal::EntryState;
use prakari::payment_plans::{
    Installment, InstallmentKind, InstallmentStanding, PaymentPlan, PlanAction,
};
use prakari::receipts::{
    FamilyStatement, FamilyStatementMember, FamilyStatementPendingClaim, FamilyStatementRow,
    LedgerRow, LedgerRowKind, PatientLedger, PaymentTaken, RowAction,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PostChargesRequest {
    pub idempotency_key: String,
    pub procedure_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ChargesPostedPayload {
    pub entry_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PaymentAllocationRequest {
    pub procedure_id: String,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TakePaymentRequest {
    pub idempotency_key: String,
    pub tender: String,
    pub amount_cents: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub source: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub allocations: Option<Vec<PaymentAllocationRequest>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PaymentTakenPayload {
    pub receipt_id: String,
    pub allocated_cents: i64,
    pub credit_cents: i64,
    pub balance_after_cents: i64,
}

impl From<PaymentTaken> for PaymentTakenPayload {
    fn from(taken: PaymentTaken) -> Self {
        PaymentTakenPayload {
            receipt_id: taken.receipt_id,
            allocated_cents: taken.allocated_cents,
            credit_cents: taken.credit_cents,
            balance_after_cents: taken.balance_after_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UnapplyRequest {
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UnappliedPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ApplyCreditRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CreditAppliedPayload {
    pub applied_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RefundRequest {
    pub idempotency_key: String,
    pub amount_cents: i64,
    pub tender: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RefundedPayload {
    pub refund_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReverseEntryRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EntryReversedPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetUpPaymentPlanRequest {
    pub idempotency_key: String,
    pub total_cents: i64,
    pub down_cents: i64,
    pub monthly_cents: i64,
    pub monthly_count: u32,
    pub first_monthly_on: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct EndPaymentPlanRequest {
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PaymentPlanIdPayload {
    pub payment_plan_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PaymentPlanInstallmentKindPayload {
    Down,
    Monthly,
}

impl From<InstallmentKind> for PaymentPlanInstallmentKindPayload {
    fn from(kind: InstallmentKind) -> Self {
        match kind {
            InstallmentKind::Down => PaymentPlanInstallmentKindPayload::Down,
            InstallmentKind::Monthly => PaymentPlanInstallmentKindPayload::Monthly,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PaymentPlanInstallmentStandingPayload {
    Paid,
    Due,
    Missed,
}

impl From<InstallmentStanding> for PaymentPlanInstallmentStandingPayload {
    fn from(standing: InstallmentStanding) -> Self {
        match standing {
            InstallmentStanding::Paid => PaymentPlanInstallmentStandingPayload::Paid,
            InstallmentStanding::Due => PaymentPlanInstallmentStandingPayload::Due,
            InstallmentStanding::Missed => PaymentPlanInstallmentStandingPayload::Missed,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PaymentPlanActionPayload {
    End,
}

impl From<PlanAction> for PaymentPlanActionPayload {
    fn from(action: PlanAction) -> Self {
        match action {
            PlanAction::End => PaymentPlanActionPayload::End,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PaymentPlanInstallmentPayload {
    pub position: i64,
    pub kind: PaymentPlanInstallmentKindPayload,
    pub due_on: String,
    pub amount_cents: i64,
    pub paid_cents: i64,
    pub standing: PaymentPlanInstallmentStandingPayload,
}

impl From<Installment> for PaymentPlanInstallmentPayload {
    fn from(installment: Installment) -> Self {
        PaymentPlanInstallmentPayload {
            position: installment.position,
            kind: installment.kind.into(),
            due_on: date_text(installment.due_on),
            amount_cents: installment.amount_cents,
            paid_cents: installment.paid_cents,
            standing: installment.standing.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PaymentPlanPayload {
    pub id: String,
    pub total_cents: i64,
    pub paid_cents: i64,
    pub balance_cents: i64,
    pub started_on: String,
    pub installments: Vec<PaymentPlanInstallmentPayload>,
    pub allowed_actions: Vec<PaymentPlanActionPayload>,
}

impl From<PaymentPlan> for PaymentPlanPayload {
    fn from(plan: PaymentPlan) -> Self {
        PaymentPlanPayload {
            id: plan.id,
            total_cents: plan.total_cents,
            paid_cents: plan.paid_cents,
            balance_cents: plan.balance_cents,
            started_on: date_text(plan.started_on),
            installments: plan.installments.into_iter().map(Into::into).collect(),
            allowed_actions: plan.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LedgerRowKindPayload {
    Charge,
    LateCancelFee,
    FeeWaiver,
    Payment,
    CreditApplied,
    Unapplied,
    Refund,
    WriteOff,
    InsurancePayment,
    InsuranceRecoupment,
    InsuranceUnposted,
    Reversal,
}

impl From<LedgerRowKind> for LedgerRowKindPayload {
    fn from(kind: LedgerRowKind) -> Self {
        match kind {
            LedgerRowKind::Charge => LedgerRowKindPayload::Charge,
            LedgerRowKind::LateCancelFee => LedgerRowKindPayload::LateCancelFee,
            LedgerRowKind::FeeWaiver => LedgerRowKindPayload::FeeWaiver,
            LedgerRowKind::Payment => LedgerRowKindPayload::Payment,
            LedgerRowKind::CreditApplied => LedgerRowKindPayload::CreditApplied,
            LedgerRowKind::Unapplied => LedgerRowKindPayload::Unapplied,
            LedgerRowKind::Refund => LedgerRowKindPayload::Refund,
            LedgerRowKind::WriteOff => LedgerRowKindPayload::WriteOff,
            LedgerRowKind::InsurancePayment => LedgerRowKindPayload::InsurancePayment,
            LedgerRowKind::InsuranceRecoupment => LedgerRowKindPayload::InsuranceRecoupment,
            LedgerRowKind::InsuranceUnposted => LedgerRowKindPayload::InsuranceUnposted,
            LedgerRowKind::Reversal => LedgerRowKindPayload::Reversal,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatePayload {
    Standing,
    Reversed,
    Reversal,
}

impl From<EntryState> for EntryStatePayload {
    fn from(state: EntryState) -> Self {
        match state {
            EntryState::Standing => EntryStatePayload::Standing,
            EntryState::Reversed => EntryStatePayload::Reversed,
            EntryState::Reversal => EntryStatePayload::Reversal,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EntryActionPayload {
    Reverse,
    Refund,
    Unapply,
    Waive,
}

impl From<RowAction> for EntryActionPayload {
    fn from(action: RowAction) -> Self {
        match action {
            RowAction::Reverse => EntryActionPayload::Reverse,
            RowAction::Refund => EntryActionPayload::Refund,
            RowAction::Unapply => EntryActionPayload::Unapply,
            RowAction::Waive => EntryActionPayload::Waive,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LedgerRowPayload {
    pub kind: LedgerRowKindPayload,
    pub occurred_on: String,
    pub code: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider: Option<String>,
    pub tender: Option<String>,
    pub payer: Option<String>,
    pub amount_cents: i64,
    pub procedure_id: Option<String>,
    pub receipt_id: Option<String>,
    pub allocation_id: Option<String>,
    pub late_cancel_fee_id: Option<String>,
    pub entry_id: String,
    pub refundable_cents: Option<i64>,
    pub reason: Option<String>,
    pub entry_state: EntryStatePayload,
    pub reverses_id: Option<String>,
    pub allowed_actions: Vec<EntryActionPayload>,
    pub entry_total_cents: i64,
}

impl From<LedgerRow> for LedgerRowPayload {
    fn from(row: LedgerRow) -> Self {
        LedgerRowPayload {
            kind: row.kind.into(),
            occurred_on: date_text(row.occurred_on),
            code: row.code,
            tooth: row.tooth,
            surfaces: row.surfaces,
            provider: row.provider,
            tender: row.tender,
            payer: row.payer,
            amount_cents: row.amount_cents,
            procedure_id: row.procedure_id,
            receipt_id: row.receipt_id,
            allocation_id: row.allocation_id,
            late_cancel_fee_id: row.late_cancel_fee_id,
            entry_id: row.entry_id,
            refundable_cents: row.refundable_cents,
            reason: row.reason,
            entry_state: row.entry_state.into(),
            reverses_id: row.reverses_id,
            allowed_actions: row.allowed_actions.into_iter().map(Into::into).collect(),
            entry_total_cents: row.entry_total_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PendingClaimPayload {
    pub claim_id: String,
    pub submitted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UnchargedProcedurePayload {
    pub procedure_id: String,
    pub code: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider: String,
    pub fee_cents: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LedgerPayload {
    pub responsible_person_id: String,
    pub balance_cents: i64,
    pub patient_due_cents: i64,
    pub insurance_pending_cents: i64,
    pub write_off_pending_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_estimate_cents: i64,
    pub insurance_estimate_basis: Option<BasisPayload>,
    pub pending_claims: Vec<PendingClaimPayload>,
    pub credit_cents: i64,
    pub applicable_credit_cents: i64,
    pub uncharged: Vec<UnchargedProcedurePayload>,
    pub rows: Vec<LedgerRowPayload>,
    pub payment_plan: Option<PaymentPlanPayload>,
}

impl From<PatientLedger> for LedgerPayload {
    fn from(ledger: PatientLedger) -> Self {
        LedgerPayload {
            responsible_person_id: ledger.responsible_person_id,
            balance_cents: ledger.balance_cents,
            patient_due_cents: ledger.patient_due_cents,
            insurance_pending_cents: ledger.insurance_pending_cents,
            write_off_pending_cents: ledger.write_off_pending_cents,
            insurance_estimate_cents: ledger.insurance_estimate_cents,
            write_off_estimate_cents: ledger.write_off_estimate_cents,
            insurance_estimate_basis: ledger.insurance_estimate_basis.map(BasisPayload::from),
            pending_claims: ledger
                .pending_claims
                .into_iter()
                .map(|claim| PendingClaimPayload {
                    claim_id: claim.claim_id,
                    submitted_at: claim.submitted_at,
                })
                .collect(),
            credit_cents: ledger.credit_cents,
            applicable_credit_cents: ledger.applicable_credit_cents,
            uncharged: ledger
                .uncharged
                .into_iter()
                .map(|procedure| UnchargedProcedurePayload {
                    procedure_id: procedure.procedure_id,
                    code: procedure.code,
                    tooth: procedure.tooth,
                    surfaces: procedure.surfaces,
                    provider: procedure.provider,
                    fee_cents: procedure.fee_cents,
                })
                .collect(),
            rows: ledger.rows.into_iter().map(Into::into).collect(),
            payment_plan: ledger.payment_plan.map(PaymentPlanPayload::from),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct FamilyStatementMemberPayload {
    pub patient_id: String,
    pub patient_name: String,
    pub balance_cents: i64,
    pub awaiting_insurance_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_pending_cents: i64,
    pub write_off_estimate_cents: i64,
    pub patient_due_cents: i64,
}

impl From<FamilyStatementMember> for FamilyStatementMemberPayload {
    fn from(member: FamilyStatementMember) -> Self {
        FamilyStatementMemberPayload {
            patient_id: member.patient_id,
            patient_name: member.patient_name,
            balance_cents: member.balance_cents,
            awaiting_insurance_cents: member.awaiting_insurance_cents,
            insurance_estimate_cents: member.insurance_estimate_cents,
            write_off_pending_cents: member.write_off_pending_cents,
            write_off_estimate_cents: member.write_off_estimate_cents,
            patient_due_cents: member.patient_due_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct FamilyStatementRowPayload {
    pub patient_id: Option<String>,
    pub patient_name: String,
    pub posted_on: String,
    pub kind: LedgerRowKindPayload,
    pub description: String,
    pub code: Option<String>,
    pub tooth: Option<String>,
    pub tender: Option<String>,
    pub payer: Option<String>,
    pub amount_cents: i64,
    pub entry_id: String,
    pub entry_state: EntryStatePayload,
}

impl From<FamilyStatementRow> for FamilyStatementRowPayload {
    fn from(row: FamilyStatementRow) -> Self {
        FamilyStatementRowPayload {
            patient_id: row.patient_id,
            patient_name: row.patient_name,
            posted_on: date_text(row.posted_on),
            kind: row.kind.into(),
            description: row.description,
            code: row.code,
            tooth: row.tooth,
            tender: row.tender,
            payer: row.payer,
            amount_cents: row.amount_cents,
            entry_id: row.entry_id,
            entry_state: row.entry_state.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct FamilyStatementPendingClaimPayload {
    pub claim_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub submitted_at: Option<String>,
    pub awaiting_insurance_cents: i64,
}

impl From<FamilyStatementPendingClaim> for FamilyStatementPendingClaimPayload {
    fn from(claim: FamilyStatementPendingClaim) -> Self {
        FamilyStatementPendingClaimPayload {
            claim_id: claim.claim_id,
            patient_id: claim.patient_id,
            patient_name: claim.patient_name,
            submitted_at: claim.submitted_at,
            awaiting_insurance_cents: claim.awaiting_insurance_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct FamilyStatementPayload {
    pub guarantor_person_id: String,
    pub guarantor_name: String,
    pub as_of: String,
    pub members: Vec<FamilyStatementMemberPayload>,
    pub rows: Vec<FamilyStatementRowPayload>,
    pub pending_claims: Vec<FamilyStatementPendingClaimPayload>,
    pub total_balance_cents: i64,
    pub total_awaiting_insurance_cents: i64,
    pub total_insurance_estimate_cents: i64,
    pub total_write_off_pending_cents: i64,
    pub total_write_off_estimate_cents: i64,
    pub total_patient_due_cents: i64,
    pub credit_cents: i64,
}

impl From<FamilyStatement> for FamilyStatementPayload {
    fn from(statement: FamilyStatement) -> Self {
        FamilyStatementPayload {
            guarantor_person_id: statement.guarantor_person_id,
            guarantor_name: statement.guarantor_name,
            as_of: date_text(statement.as_of),
            members: statement.members.into_iter().map(Into::into).collect(),
            rows: statement.rows.into_iter().map(Into::into).collect(),
            pending_claims: statement
                .pending_claims
                .into_iter()
                .map(Into::into)
                .collect(),
            total_balance_cents: statement.total_balance_cents,
            total_awaiting_insurance_cents: statement.total_awaiting_insurance_cents,
            total_insurance_estimate_cents: statement.total_insurance_estimate_cents,
            total_write_off_pending_cents: statement.total_write_off_pending_cents,
            total_write_off_estimate_cents: statement.total_write_off_estimate_cents,
            total_patient_due_cents: statement.total_patient_due_cents,
            credit_cents: statement.credit_cents,
        }
    }
}
