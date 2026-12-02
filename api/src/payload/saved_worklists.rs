use prakari::saved_worklists::{
    ColumnPredicate, PredicateOp, SavedWorklist, SavedWorklistFilters, SortDir,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SortDirPayload {
    Asc,
    Desc,
}

impl From<SortDir> for SortDirPayload {
    fn from(value: SortDir) -> Self {
        match value {
            SortDir::Asc => SortDirPayload::Asc,
            SortDir::Desc => SortDirPayload::Desc,
        }
    }
}

impl From<SortDirPayload> for SortDir {
    fn from(value: SortDirPayload) -> Self {
        match value {
            SortDirPayload::Asc => SortDir::Asc,
            SortDirPayload::Desc => SortDir::Desc,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PredicateOpPayload {
    Eq,
    Contains,
    Gte,
    Lte,
}

impl From<PredicateOp> for PredicateOpPayload {
    fn from(value: PredicateOp) -> Self {
        match value {
            PredicateOp::Eq => PredicateOpPayload::Eq,
            PredicateOp::Contains => PredicateOpPayload::Contains,
            PredicateOp::Gte => PredicateOpPayload::Gte,
            PredicateOp::Lte => PredicateOpPayload::Lte,
        }
    }
}

impl From<PredicateOpPayload> for PredicateOp {
    fn from(value: PredicateOpPayload) -> Self {
        match value {
            PredicateOpPayload::Eq => PredicateOp::Eq,
            PredicateOpPayload::Contains => PredicateOp::Contains,
            PredicateOpPayload::Gte => PredicateOp::Gte,
            PredicateOpPayload::Lte => PredicateOp::Lte,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ColumnPredicatePayload {
    pub column: String,
    pub op: PredicateOpPayload,
    pub value: String,
}

impl From<ColumnPredicate> for ColumnPredicatePayload {
    fn from(value: ColumnPredicate) -> Self {
        Self {
            column: value.column,
            op: value.op.into(),
            value: value.value,
        }
    }
}

impl From<ColumnPredicatePayload> for ColumnPredicate {
    fn from(value: ColumnPredicatePayload) -> Self {
        Self {
            column: value.column,
            op: value.op.into(),
            value: value.value,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SavedWorklistFiltersPayload {
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub carrier_id: Option<String>,
    #[serde(default)]
    pub appointment_type_id: Option<String>,
    #[serde(default)]
    pub weekday: Option<String>,
    #[serde(default)]
    pub patient_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub procedure_code_id: Option<String>,
    #[serde(default)]
    pub min_days: Option<u32>,
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub predicates: Vec<ColumnPredicatePayload>,
}

impl From<SavedWorklistFilters> for SavedWorklistFiltersPayload {
    fn from(value: SavedWorklistFilters) -> Self {
        Self {
            period: value.period,
            from: value.from,
            to: value.to,
            office_id: value.office_id,
            provider_id: value.provider_id,
            carrier_id: value.carrier_id,
            appointment_type_id: value.appointment_type_id,
            weekday: value.weekday,
            patient_id: value.patient_id,
            user_id: value.user_id,
            procedure_code_id: value.procedure_code_id,
            min_days: value.min_days,
            group_by: value.group_by,
            predicates: value.predicates.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<SavedWorklistFiltersPayload> for SavedWorklistFilters {
    fn from(value: SavedWorklistFiltersPayload) -> Self {
        Self {
            period: value.period,
            from: value.from,
            to: value.to,
            office_id: value.office_id,
            provider_id: value.provider_id,
            carrier_id: value.carrier_id,
            appointment_type_id: value.appointment_type_id,
            weekday: value.weekday,
            patient_id: value.patient_id,
            user_id: value.user_id,
            procedure_code_id: value.procedure_code_id,
            min_days: value.min_days,
            group_by: value.group_by,
            predicates: value.predicates.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SavedWorklistPayload {
    pub id: String,
    pub name: String,
    pub source_report: String,
    pub source_title: String,
    pub filters: SavedWorklistFiltersPayload,
    pub columns: Vec<String>,
    pub sort_column: Option<String>,
    pub sort_dir: SortDirPayload,
    pub shared: bool,
    pub created_by: String,
    pub created_by_name: String,
    pub created_at: String,
    pub updated_at: String,
    pub retired: bool,
}

impl From<SavedWorklist> for SavedWorklistPayload {
    fn from(value: SavedWorklist) -> Self {
        Self {
            id: value.id,
            name: value.name,
            source_report: value.source_report,
            source_title: value.source_title,
            filters: value.filters.into(),
            columns: value.columns,
            sort_column: value.sort_column,
            sort_dir: value.sort_dir.into(),
            shared: value.shared,
            created_by: value.created_by,
            created_by_name: value.created_by_name,
            created_at: value.created_at,
            updated_at: value.updated_at,
            retired: value.retired,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateSavedWorklistRequest {
    pub idempotency_key: String,
    pub name: String,
    pub source_report: String,
    #[serde(default)]
    pub filters: SavedWorklistFiltersPayload,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub sort_column: Option<String>,
    #[serde(default = "default_sort_dir")]
    pub sort_dir: SortDirPayload,
    #[serde(default)]
    pub shared: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UpdateSavedWorklistRequest {
    pub idempotency_key: String,
    pub name: String,
    #[serde(default)]
    pub filters: SavedWorklistFiltersPayload,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub sort_column: Option<String>,
    #[serde(default = "default_sort_dir")]
    pub sort_dir: SortDirPayload,
    #[serde(default)]
    pub shared: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RetireSavedWorklistRequest {
    pub idempotency_key: String,
}

fn default_sort_dir() -> SortDirPayload {
    SortDirPayload::Asc
}
