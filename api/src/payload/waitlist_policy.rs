use prakari::schedule::CancelAppointmentDetail;
use prakari::waitlist_policy::{
    AcceptedWaitlistOffer, AppointmentDepositSummary, DeclinedWaitlistOffer, LateCancelFeeView,
    PracticePolicies, WaitlistBoard, WaitlistEntryView, WaitlistOfferView, WaitlistPriority,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
pub struct PracticePoliciesPayload {
    pub late_cancel_hours: i64,
    pub late_cancel_fee_cents: i64,
    pub late_cancel_fee_code: String,
    pub long_visit_threshold_minutes: i64,
    pub long_visit_deposit_cents: i64,
    pub forbid_delete_finalized_perio: bool,
}

impl From<PracticePolicies> for PracticePoliciesPayload {
    fn from(policies: PracticePolicies) -> Self {
        PracticePoliciesPayload {
            late_cancel_hours: policies.late_cancel_hours,
            late_cancel_fee_cents: policies.late_cancel_fee_cents,
            late_cancel_fee_code: policies.late_cancel_fee_code,
            long_visit_threshold_minutes: policies.long_visit_threshold_minutes,
            long_visit_deposit_cents: policies.long_visit_deposit_cents,
            forbid_delete_finalized_perio: policies.forbid_delete_finalized_perio,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetPracticePoliciesRequest {
    pub idempotency_key: String,
    pub late_cancel_hours: i64,
    pub late_cancel_fee_cents: i64,
    pub late_cancel_fee_code: String,
    pub long_visit_threshold_minutes: i64,
    pub long_visit_deposit_cents: i64,
    #[serde(default)]
    #[ts(optional)]
    pub forbid_delete_finalized_perio: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WaitlistPriorityPayload {
    Urgent,
    Normal,
}

impl From<WaitlistPriority> for WaitlistPriorityPayload {
    fn from(priority: WaitlistPriority) -> Self {
        match priority {
            WaitlistPriority::Urgent => WaitlistPriorityPayload::Urgent,
            WaitlistPriority::Normal => WaitlistPriorityPayload::Normal,
        }
    }
}

impl From<WaitlistPriorityPayload> for WaitlistPriority {
    fn from(priority: WaitlistPriorityPayload) -> Self {
        match priority {
            WaitlistPriorityPayload::Urgent => WaitlistPriority::Urgent,
            WaitlistPriorityPayload::Normal => WaitlistPriority::Normal,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AddWaitlistEntryRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub patient_id: String,
    pub provider_id: Option<String>,
    pub appointment_type_id: Option<String>,
    pub needed_minutes: i64,
    pub priority: WaitlistPriorityPayload,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WaitlistEntryAddedPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WaitlistEntryRemovedPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct WaitlistActionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WaitlistEntryPayload {
    pub id: String,
    pub position: i64,
    pub office_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub chart_id: String,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub appointment_type_id: Option<String>,
    pub appointment_type_name: Option<String>,
    pub needed_minutes: i64,
    pub priority: WaitlistPriorityPayload,
    pub notes: Option<String>,
    pub status: String,
    pub added_at: String,
    pub booked_appointment_id: Option<String>,
}

impl From<WaitlistEntryView> for WaitlistEntryPayload {
    fn from(entry: WaitlistEntryView) -> Self {
        WaitlistEntryPayload {
            id: entry.id,
            position: entry.position,
            office_id: entry.office_id,
            patient_id: entry.patient_id,
            patient_name: entry.patient_name,
            chart_id: entry.chart_id,
            provider_id: entry.provider_id,
            provider_name: entry.provider_name,
            appointment_type_id: entry.appointment_type_id,
            appointment_type_name: entry.appointment_type_name,
            needed_minutes: entry.needed_minutes,
            priority: entry.priority.into(),
            notes: entry.notes,
            status: entry.status,
            added_at: entry.added_at,
            booked_appointment_id: entry.booked_appointment_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WaitlistOfferPayload {
    pub id: String,
    pub waitlist_entry_id: String,
    pub source_appointment_id: String,
    pub office_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub starts_local: String,
    pub ends_local: String,
    pub operatory_id: Option<String>,
    pub operatory_name: Option<String>,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub offer_order: i64,
    pub status: String,
    pub allowed_actions: Vec<String>,
    pub offered_at: Option<String>,
    pub responded_at: Option<String>,
    pub booked_appointment_id: Option<String>,
}

impl From<WaitlistOfferView> for WaitlistOfferPayload {
    fn from(offer: WaitlistOfferView) -> Self {
        WaitlistOfferPayload {
            id: offer.id,
            waitlist_entry_id: offer.waitlist_entry_id,
            source_appointment_id: offer.source_appointment_id,
            office_id: offer.office_id,
            patient_id: offer.patient_id,
            patient_name: offer.patient_name,
            starts_local: offer.starts_local,
            ends_local: offer.ends_local,
            operatory_id: offer.operatory_id,
            operatory_name: offer.operatory_name,
            provider_id: offer.provider_id,
            provider_name: offer.provider_name,
            offer_order: offer.offer_order,
            status: offer.status,
            allowed_actions: offer.allowed_actions,
            offered_at: offer.offered_at,
            responded_at: offer.responded_at,
            booked_appointment_id: offer.booked_appointment_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WaitlistBoardPayload {
    pub office_id: String,
    pub entries: Vec<WaitlistEntryPayload>,
    pub offers: Vec<WaitlistOfferPayload>,
}

impl From<WaitlistBoard> for WaitlistBoardPayload {
    fn from(board: WaitlistBoard) -> Self {
        WaitlistBoardPayload {
            office_id: board.office_id,
            entries: board.entries.into_iter().map(Into::into).collect(),
            offers: board.offers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AcceptedWaitlistOfferPayload {
    pub offer_id: String,
    pub waitlist_entry_id: String,
    pub appointment_id: String,
}

impl From<AcceptedWaitlistOffer> for AcceptedWaitlistOfferPayload {
    fn from(accepted: AcceptedWaitlistOffer) -> Self {
        AcceptedWaitlistOfferPayload {
            offer_id: accepted.offer_id,
            waitlist_entry_id: accepted.waitlist_entry_id,
            appointment_id: accepted.appointment_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DeclinedWaitlistOfferPayload {
    pub offer_id: String,
    pub next_offer_id: Option<String>,
}

impl From<DeclinedWaitlistOffer> for DeclinedWaitlistOfferPayload {
    fn from(declined: DeclinedWaitlistOffer) -> Self {
        DeclinedWaitlistOfferPayload {
            offer_id: declined.offer_id,
            next_offer_id: declined.next_offer_id,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct WaiveLateCancelFeeRequest {
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LateCancelFeePayload {
    pub id: String,
    pub appointment_id: String,
    pub patient_id: String,
    pub office_id: String,
    pub journal_entry_id: String,
    pub amount_cents: i64,
    pub code: String,
    pub note: String,
    pub waived_at: Option<String>,
    pub waived_by: Option<String>,
    pub waive_reason: Option<String>,
    pub waive_journal_entry_id: Option<String>,
}

impl From<LateCancelFeeView> for LateCancelFeePayload {
    fn from(fee: LateCancelFeeView) -> Self {
        LateCancelFeePayload {
            id: fee.id,
            appointment_id: fee.appointment_id,
            patient_id: fee.patient_id,
            office_id: fee.office_id,
            journal_entry_id: fee.journal_entry_id,
            amount_cents: fee.amount_cents,
            code: fee.code,
            note: fee.note,
            waived_at: fee.waived_at,
            waived_by: fee.waived_by,
            waive_reason: fee.waive_reason,
            waive_journal_entry_id: fee.waive_journal_entry_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppointmentDepositPayload {
    pub id: String,
    pub appointment_id: String,
    pub status: String,
    pub allowed_actions: Vec<String>,
    pub held: bool,
    pub required_cents: i64,
    pub collected_cents: i64,
    pub receipt_id: Option<String>,
    pub policy_notice: String,
    pub confirmation_text: Option<String>,
    pub collected_at: Option<String>,
    pub applied_at: Option<String>,
}

impl From<AppointmentDepositSummary> for AppointmentDepositPayload {
    fn from(deposit: AppointmentDepositSummary) -> Self {
        AppointmentDepositPayload {
            id: deposit.id,
            appointment_id: deposit.appointment_id,
            status: deposit.status,
            allowed_actions: deposit.allowed_actions,
            held: deposit.held,
            required_cents: deposit.required_cents,
            collected_cents: deposit.collected_cents,
            receipt_id: deposit.receipt_id,
            policy_notice: deposit.policy_notice,
            confirmation_text: deposit.confirmation_text,
            collected_at: deposit.collected_at,
            applied_at: deposit.applied_at,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CollectDepositRequest {
    pub idempotency_key: String,
    pub amount_cents: i64,
    pub method: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ApplyDepositRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DepositAppliedPayload {
    pub appointment_id: String,
    pub applied_cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CancelAppointmentPayload {
    pub event_id: String,
    pub late_cancel_fee_id: Option<String>,
    pub late_cancel_fee_cents: Option<i64>,
    pub waitlist_offers_created: i64,
}

impl From<CancelAppointmentDetail> for CancelAppointmentPayload {
    fn from(detail: CancelAppointmentDetail) -> Self {
        CancelAppointmentPayload {
            event_id: detail.event_id,
            late_cancel_fee_id: detail.late_cancel_fee_id,
            late_cancel_fee_cents: detail.late_cancel_fee_cents,
            waitlist_offers_created: detail.waitlist_offers_created,
        }
    }
}
