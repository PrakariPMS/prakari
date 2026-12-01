use prakari::dates::date_text;
use prakari::labs::Lab;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
pub struct LabPayload {
    pub id: String,
    pub name: String,
    pub phone: Option<String>,
    pub turnaround_business_days: i64,
    pub due_on: String,
}

impl From<Lab> for LabPayload {
    fn from(lab: Lab) -> Self {
        LabPayload {
            id: lab.id,
            name: lab.name,
            phone: lab.phone,
            turnaround_business_days: lab.turnaround_business_days,
            due_on: date_text(lab.due_on),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetLabRequest {
    pub idempotency_key: String,
    pub name: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub phone: Option<String>,
    pub turnaround_business_days: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LabSetPayload {
    pub id: String,
}
