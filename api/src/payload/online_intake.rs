use prakari::dates::date_text;
use prakari::online_intake::{
    AcceptedWebIntakeRequest, CreatedOnlineBooking, OnlineBookingOpenings, OnlineBookingRule,
    OnlineBookingSlot, WebIntakeRequestState, WebIntakeRequestView,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{FormTypePayload, ReliabilityOverrideRequest, ReliabilitySummaryPayload};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OnlineBookingRulePayload {
    pub id: String,
    pub office_id: String,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub default_minutes: Option<i64>,
    pub enabled: bool,
    pub earliest_time: String,
    pub latest_time: String,
    pub require_in_network: bool,
    pub require_pre_arrival_forms: bool,
}

impl From<OnlineBookingRule> for OnlineBookingRulePayload {
    fn from(rule: OnlineBookingRule) -> Self {
        OnlineBookingRulePayload {
            id: rule.id,
            office_id: rule.office_id,
            appointment_type_id: rule.appointment_type_id,
            appointment_type_name: rule.appointment_type_name,
            default_minutes: rule.default_minutes,
            enabled: rule.enabled,
            earliest_time: rule.earliest_time,
            latest_time: rule.latest_time,
            require_in_network: rule.require_in_network,
            require_pre_arrival_forms: rule.require_pre_arrival_forms,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetOnlineBookingRuleRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub appointment_type_id: String,
    pub enabled: bool,
    pub earliest_time: String,
    pub latest_time: String,
    pub require_in_network: bool,
    pub require_pre_arrival_forms: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OnlineBookingSlotPayload {
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub starts_local: String,
    pub minutes: i64,
    pub provider_id: String,
    pub provider_name: String,
    pub operatory_id: String,
    pub operatory_name: String,
    pub exam_dentist_id: Option<String>,
    pub in_network: Option<bool>,
}

impl From<OnlineBookingSlot> for OnlineBookingSlotPayload {
    fn from(slot: OnlineBookingSlot) -> Self {
        OnlineBookingSlotPayload {
            appointment_type_id: slot.appointment_type_id,
            appointment_type_name: slot.appointment_type_name,
            starts_local: slot.starts_local,
            minutes: slot.minutes,
            provider_id: slot.provider_id,
            provider_name: slot.provider_name,
            operatory_id: slot.operatory_id,
            operatory_name: slot.operatory_name,
            exam_dentist_id: slot.exam_dentist_id,
            in_network: slot.in_network,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OnlineBookingOpeningsPayload {
    pub released_types: Vec<OnlineBookingRulePayload>,
    pub slots: Vec<OnlineBookingSlotPayload>,
    pub truncated: bool,
}

impl From<OnlineBookingOpenings> for OnlineBookingOpeningsPayload {
    fn from(openings: OnlineBookingOpenings) -> Self {
        OnlineBookingOpeningsPayload {
            released_types: openings
                .released_types
                .into_iter()
                .map(Into::into)
                .collect(),
            slots: openings.slots.into_iter().map(Into::into).collect(),
            truncated: openings.truncated,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WebIntakeRequestStatusPayload {
    Pending,
    Accepted,
    Declined,
}

impl From<WebIntakeRequestState> for WebIntakeRequestStatusPayload {
    fn from(state: WebIntakeRequestState) -> Self {
        match state {
            WebIntakeRequestState::Pending => WebIntakeRequestStatusPayload::Pending,
            WebIntakeRequestState::Accepted => WebIntakeRequestStatusPayload::Accepted,
            WebIntakeRequestState::Declined => WebIntakeRequestStatusPayload::Declined,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WebIntakeRequestPayload {
    pub id: String,
    pub office_id: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: String,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chief_concern: Option<String>,
    pub requested_appointment_type_id: String,
    pub requested_appointment_type_name: String,
    pub default_minutes: Option<i64>,
    pub requested_provider_id: Option<String>,
    pub requested_provider_name: Option<String>,
    pub requested_starts_local: Option<String>,
    pub insurance_plan_id: Option<String>,
    pub insurance_plan_name: Option<String>,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub has_card_front: bool,
    pub has_card_back: bool,
    pub pre_arrival_forms_completed: bool,
    pub status: WebIntakeRequestStatusPayload,
    pub allowed_actions: Vec<String>,
    pub submitted_at: String,
    pub patient_id: Option<String>,
    pub appointment_id: Option<String>,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub matched_patient_reliability: Option<ReliabilitySummaryPayload>,
}

impl From<WebIntakeRequestView> for WebIntakeRequestPayload {
    fn from(view: WebIntakeRequestView) -> Self {
        WebIntakeRequestPayload {
            id: view.id,
            office_id: view.office_id,
            first_name: view.first_name,
            last_name: view.last_name,
            birth_date: date_text(view.birth_date),
            mobile_phone: view.mobile_phone,
            email: view.email,
            chief_concern: view.chief_concern,
            requested_appointment_type_id: view.requested_appointment_type_id,
            requested_appointment_type_name: view.requested_appointment_type_name,
            default_minutes: view.default_minutes,
            requested_provider_id: view.requested_provider_id,
            requested_provider_name: view.requested_provider_name,
            requested_starts_local: view.requested_starts_local,
            insurance_plan_id: view.insurance_plan_id,
            insurance_plan_name: view.insurance_plan_name,
            member_id: view.member_id,
            group_number: view.group_number,
            has_card_front: view.has_card_front,
            has_card_back: view.has_card_back,
            pre_arrival_forms_completed: view.pre_arrival_forms_completed,
            status: view.status.into(),
            allowed_actions: view.allowed_actions,
            submitted_at: view.submitted_at,
            patient_id: view.patient_id,
            appointment_id: view.appointment_id,
            decided_at: view.decided_at,
            decided_by: view.decided_by,
            matched_patient_reliability: view.matched_patient_reliability.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SubmitWebIntakeRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: String,
    #[serde(default)]
    pub mobile_phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub chief_concern: Option<String>,
    pub requested_appointment_type_id: String,
    #[serde(default)]
    pub requested_provider_id: Option<String>,
    #[serde(default)]
    pub requested_starts_local: Option<String>,
    #[serde(default)]
    pub insurance_plan_id: Option<String>,
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub group_number: Option<String>,
    #[serde(default)]
    pub card_front_base64: Option<String>,
    #[serde(default)]
    pub card_back_base64: Option<String>,
    #[serde(default)]
    pub pre_arrival_forms_completed: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AcceptWebIntakeRequestBody {
    pub idempotency_key: String,
    pub starts_local: String,
    pub minutes: i64,
    pub operatory_id: String,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub exam_dentist_id: Option<String>,
    #[serde(default)]
    pub double_booking_override: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reliability_override: Option<ReliabilityOverrideRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct AcceptedWebIntakeRequestPayload {
    pub request_id: String,
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
    pub appointment_id: String,
    pub coverage_id: Option<String>,
    pub card_document_ids: Vec<String>,
}

impl From<AcceptedWebIntakeRequest> for AcceptedWebIntakeRequestPayload {
    fn from(accepted: AcceptedWebIntakeRequest) -> Self {
        AcceptedWebIntakeRequestPayload {
            request_id: accepted.request_id,
            patient_id: accepted.patient_id,
            person_id: accepted.person_id,
            chart_id: accepted.chart_id,
            appointment_id: accepted.appointment_id,
            coverage_id: accepted.coverage_id,
            card_document_ids: accepted.card_document_ids,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct DeclineWebIntakeRequestBody {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct OnlineFormAttestationPayload {
    pub form_type: FormTypePayload,
    pub signer_name: String,
    #[serde(default)]
    pub signed_on: Option<String>,
    #[serde(default)]
    pub filed_from: Option<String>,
    #[serde(default)]
    pub document_base64: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateOnlineBookingRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub appointment_type_id: String,
    pub starts_local: String,
    #[serde(default)]
    pub minutes: Option<i64>,
    pub provider_id: String,
    pub operatory_id: String,
    #[serde(default)]
    pub exam_dentist_id: Option<String>,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: String,
    #[serde(default)]
    pub mobile_phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub chief_concern: Option<String>,
    #[serde(default)]
    pub insurance_plan_id: Option<String>,
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub group_number: Option<String>,
    #[serde(default)]
    pub card_front_base64: Option<String>,
    #[serde(default)]
    pub card_back_base64: Option<String>,
    #[serde(default)]
    pub completed_forms: Vec<OnlineFormAttestationPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CreatedOnlineBookingPayload {
    pub request_id: String,
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
    pub appointment_id: String,
    pub coverage_id: Option<String>,
    pub card_document_ids: Vec<String>,
    pub form_signature_ids: Vec<String>,
    pub missing_forms_count: u8,
}

impl From<CreatedOnlineBooking> for CreatedOnlineBookingPayload {
    fn from(created: CreatedOnlineBooking) -> Self {
        CreatedOnlineBookingPayload {
            request_id: created.request_id,
            patient_id: created.patient_id,
            person_id: created.person_id,
            chart_id: created.chart_id,
            appointment_id: created.appointment_id,
            coverage_id: created.coverage_id,
            card_document_ids: created.card_document_ids,
            form_signature_ids: created.form_signature_ids,
            missing_forms_count: created.missing_forms_count,
        }
    }
}
