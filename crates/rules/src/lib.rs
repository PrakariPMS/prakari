#![cfg_attr(not(any(test, feature = "ts")), no_std)]
#![forbid(unsafe_code)]
extern crate alloc;
#[macro_use]
mod macros;
pub mod breakglass_lifecycle;
pub mod claim_lifecycle;
pub mod clinical_lifecycle;
pub mod coverage_order;
pub mod deactivation_lifecycle;
pub mod delivery_lifecycle;
pub mod finding_types;
pub mod integration_lifecycle;
pub mod journal_lifecycle;
pub mod lab_case_lifecycle;
pub mod mcp_delivery_lifecycle;
pub mod money;
pub mod patient_record_lifecycle;
pub mod perio_lifecycle;
pub mod perio_rules;
pub mod plan_lifecycle;
pub mod prescribing;
pub mod referral_lifecycle;
pub mod sql_names;
pub mod task_lifecycle;
pub mod visit_state;
pub mod web_staging_lifecycle;
pub mod workflow_rule_lifecycle;
pub mod workflow_run_lifecycle;
