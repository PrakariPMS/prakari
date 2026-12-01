use prakari::dates::date_text;
use prakari::good_faith::{CopyItem, GoodFaithCopy, GoodFaithRead, LineKind};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct GiveGoodFaithEstimateRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum GoodFaithLineKindPayload {
    Visit,
    Separate,
}

impl From<LineKind> for GoodFaithLineKindPayload {
    fn from(kind: LineKind) -> Self {
        match kind {
            LineKind::Visit => GoodFaithLineKindPayload::Visit,
            LineKind::Separate => GoodFaithLineKindPayload::Separate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum GoodFaithActionPayload {
    Give,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct GoodFaithItemPayload {
    pub kind: GoodFaithLineKindPayload,
    pub plan_item_id: String,
    pub code: String,
    pub description: String,
    pub tooth: Option<String>,
    pub fee_cents: Option<i64>,
}

impl From<CopyItem> for GoodFaithItemPayload {
    fn from(item: CopyItem) -> Self {
        GoodFaithItemPayload {
            kind: item.kind.into(),
            plan_item_id: item.plan_item_id,
            code: item.code,
            description: item.description,
            tooth: item.tooth,
            fee_cents: item.fee_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct GoodFaithCopyPayload {
    pub id: String,
    pub appointment_id: String,
    pub patient_name: String,
    pub patient_birth_date: String,
    pub practice_name: String,
    pub billing_npi: String,
    pub tax_id: String,
    pub office_address: String,
    pub primary_service: String,
    pub scheduled_on: String,
    pub service_on: String,
    pub due_on: Option<String>,
    pub provided_on: String,
    pub total_cents: i64,
    pub items: Vec<GoodFaithItemPayload>,
}

impl From<GoodFaithCopy> for GoodFaithCopyPayload {
    fn from(copy: GoodFaithCopy) -> Self {
        GoodFaithCopyPayload {
            id: copy.id,
            appointment_id: copy.appointment_id,
            patient_name: copy.patient_name,
            patient_birth_date: date_text(copy.patient_birth_date),
            practice_name: copy.practice_name,
            billing_npi: copy.billing_npi,
            tax_id: copy.tax_id,
            office_address: copy.office_address,
            primary_service: copy.primary_service,
            scheduled_on: date_text(copy.scheduled_on),
            service_on: date_text(copy.service_on),
            due_on: copy.due_on.map(date_text),
            provided_on: date_text(copy.provided_on),
            total_cents: copy.total_cents,
            items: copy.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct GoodFaithReadPayload {
    pub scheduled_on: String,
    pub service_on: String,
    pub due_on: Option<String>,
    pub coverage_in_force: bool,
    pub changed: bool,
    pub latest: Option<GoodFaithCopyPayload>,
    pub allowed_actions: Vec<GoodFaithActionPayload>,
}

impl From<GoodFaithRead> for GoodFaithReadPayload {
    fn from(read: GoodFaithRead) -> Self {
        GoodFaithReadPayload {
            scheduled_on: date_text(read.scheduled_on),
            service_on: date_text(read.service_on),
            due_on: read.due_on.map(date_text),
            coverage_in_force: read.coverage_in_force,
            changed: read.changed,
            latest: read.latest.map(Into::into),
            allowed_actions: if read.can_give {
                vec![GoodFaithActionPayload::Give]
            } else {
                Vec::new()
            },
        }
    }
}
