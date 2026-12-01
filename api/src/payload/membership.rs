use prakari::dates::date_text;
use prakari::membership::{
    EnrolledMembership, MembershipAction, MembershipPlanSummary, MembershipTerm, PatientMembership,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct EnrolMembershipRequest {
    pub discount_plan_id: String,
    pub office_id: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MembershipActionPayload {
    Enrol,
    Renew,
}

impl From<MembershipAction> for MembershipActionPayload {
    fn from(action: MembershipAction) -> Self {
        match action {
            MembershipAction::Enrol => MembershipActionPayload::Enrol,
            MembershipAction::Renew => MembershipActionPayload::Renew,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MembershipPlanPayload {
    pub id: String,
    pub name: String,
    pub fee_cents: Option<i64>,
    pub discount_percent: i64,
}

impl From<MembershipPlanSummary> for MembershipPlanPayload {
    fn from(plan: MembershipPlanSummary) -> Self {
        MembershipPlanPayload {
            id: plan.id,
            name: plan.name,
            fee_cents: plan.fee_cents,
            discount_percent: plan.discount_percent,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MembershipTermPayload {
    pub plan: String,
    pub from: String,
    pub to: Option<String>,
    pub fee_open_cents: i64,
    pub charged: bool,
}

impl From<MembershipTerm> for MembershipTermPayload {
    fn from(term: MembershipTerm) -> Self {
        MembershipTermPayload {
            plan: term.plan,
            from: date_text(term.from),
            to: term.to.map(date_text),
            fee_open_cents: term.fee_open_cents,
            charged: term.charged,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientMembershipPayload {
    pub plans: Vec<MembershipPlanPayload>,
    pub term: Option<MembershipTermPayload>,
    pub allowed_actions: Vec<MembershipActionPayload>,
}

impl From<PatientMembership> for PatientMembershipPayload {
    fn from(read: PatientMembership) -> Self {
        PatientMembershipPayload {
            plans: read.plans.into_iter().map(Into::into).collect(),
            term: read.term.map(Into::into),
            allowed_actions: read.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EnrolledMembershipPayload {
    pub subscription_id: String,
    pub plan: String,
    pub from: String,
    pub to: String,
    pub fee_procedure_id: String,
    pub fee_cents: i64,
}

impl From<EnrolledMembership> for EnrolledMembershipPayload {
    fn from(enrolled: EnrolledMembership) -> Self {
        EnrolledMembershipPayload {
            subscription_id: enrolled.subscription_id,
            plan: enrolled.plan,
            from: date_text(enrolled.from),
            to: date_text(enrolled.to),
            fee_procedure_id: enrolled.fee_procedure_id,
            fee_cents: enrolled.fee_cents,
        }
    }
}
