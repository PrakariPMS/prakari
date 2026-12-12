use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::commands::CommandError;
use crate::db::DbError;

pub const FORMAT_VERSION: u32 = 1;
pub const FORMAT_VERSION_V2: u32 = 2;
pub const MANIFEST_FILE: &str = "manifest.json";
pub const PRACTICE_FILE: &str = "practice.json";
pub const PROCEDURE_CODES_FILE: &str = "procedure_codes.jsonl";
pub const FEE_SCHEDULES_FILE: &str = "fee_schedules.jsonl";
pub const FEES_FILE: &str = "fees.jsonl";
pub const PROVIDERS_FILE: &str = "providers.jsonl";
pub const OPERATORIES_FILE: &str = "operatories.jsonl";
pub const PATIENTS_FILE: &str = "patients.jsonl";
pub const RESPONSIBLE_PARTIES_FILE: &str = "responsible_parties.jsonl";
pub const INSURANCE_CARRIERS_FILE: &str = "insurance_carriers.jsonl";
pub const INSURANCE_PLANS_FILE: &str = "insurance_plans.jsonl";
pub const PATIENT_COVERAGES_FILE: &str = "patient_coverages.jsonl";
pub const APPOINTMENT_TYPES_FILE: &str = "appointment_types.jsonl";
pub const AVAILABILITY_RULES_FILE: &str = "availability_rules.jsonl";
pub const APPOINTMENTS_FILE: &str = "appointments.jsonl";
pub const COMPLETED_PROCEDURES_FILE: &str = "completed_procedures.jsonl";
pub const TREATMENT_PLANS_FILE: &str = concat!("treatment", "_plans.jsonl");
pub const CLINICAL_NOTES_FILE: &str = "clinical_notes.jsonl";
pub const PERIO_EXAMS_FILE: &str = "perio_exams.jsonl";
pub const DOCUMENTS_FILE: &str = "documents.jsonl";
pub const OPENING_BALANCES_FILE: &str = "opening_balances.jsonl";
pub const HISTORICAL_LEDGER_LINES_FILE: &str = "historical_ledger_lines.jsonl";
pub const HISTORICAL_CLAIMS_FILE: &str = "historical_claims.jsonl";
pub const RECALL_TYPES_FILE: &str = "recall_types.jsonl";
pub const PATIENT_RECALLS_FILE: &str = "patient_recalls.jsonl";
pub const EXCEPTIONS_FILE: &str = "exceptions.jsonl";
pub const RECONCILIATION_TOTALS_FILE: &str = "reconciliation_totals.json";

pub const KNOWN_MANIFEST_FILES: &[&str] = &[
    PRACTICE_FILE,
    PROCEDURE_CODES_FILE,
    FEE_SCHEDULES_FILE,
    FEES_FILE,
    PROVIDERS_FILE,
    OPERATORIES_FILE,
    PATIENTS_FILE,
    RESPONSIBLE_PARTIES_FILE,
    APPOINTMENT_TYPES_FILE,
    AVAILABILITY_RULES_FILE,
    APPOINTMENTS_FILE,
    COMPLETED_PROCEDURES_FILE,
    OPENING_BALANCES_FILE,
    HISTORICAL_CLAIMS_FILE,
    RECALL_TYPES_FILE,
    PATIENT_RECALLS_FILE,
    EXCEPTIONS_FILE,
];

pub const KNOWN_MANIFEST_FILES_V2: &[&str] = &[
    PRACTICE_FILE,
    PROCEDURE_CODES_FILE,
    FEE_SCHEDULES_FILE,
    FEES_FILE,
    PROVIDERS_FILE,
    OPERATORIES_FILE,
    PATIENTS_FILE,
    RESPONSIBLE_PARTIES_FILE,
    INSURANCE_CARRIERS_FILE,
    INSURANCE_PLANS_FILE,
    PATIENT_COVERAGES_FILE,
    APPOINTMENT_TYPES_FILE,
    AVAILABILITY_RULES_FILE,
    APPOINTMENTS_FILE,
    COMPLETED_PROCEDURES_FILE,
    TREATMENT_PLANS_FILE,
    CLINICAL_NOTES_FILE,
    PERIO_EXAMS_FILE,
    DOCUMENTS_FILE,
    OPENING_BALANCES_FILE,
    HISTORICAL_LEDGER_LINES_FILE,
    HISTORICAL_CLAIMS_FILE,
    RECALL_TYPES_FILE,
    PATIENT_RECALLS_FILE,
    EXCEPTIONS_FILE,
    RECONCILIATION_TOTALS_FILE,
];

pub const IGNORED_OS_FILES: &[&str] = &[".DS_Store", "Thumbs.db"];

pub mod keys {
    pub const OFFICES: &str = "offices";
    pub const PROCEDURE_CODES: &str = "procedure_codes";
    pub const PROCEDURE_CODES_SKIPPED: &str = "procedure_codes.skipped";
    pub const FEE_SCHEDULES: &str = "fee_schedules";
    pub const FEE_SCHEDULES_SKIPPED: &str = "fee_schedules.skipped";
    pub const FEE_SCHEDULES_HIDDEN: &str = "fee_schedules.hidden";
    pub const FEES: &str = "fees";
    pub const FEES_SKIPPED: &str = "fees.skipped";
    pub const PROVIDERS: &str = "providers";
    pub const PROVIDERS_SKIPPED: &str = "providers.skipped";
    pub const PROVIDERS_HIDDEN: &str = "providers.hidden";
    pub const OPERATORIES: &str = "operatories";
    pub const OPERATORIES_SKIPPED: &str = "operatories.skipped";
    pub const OPERATORIES_HIDDEN: &str = "operatories.hidden";
    pub const PATIENTS: &str = "patients";
    pub const PATIENTS_SKIPPED: &str = "patients.skipped";
    pub const CHART_NUMBERS_DUPLICATE: &str = "patients.duplicate_chart_number";
    pub const RESPONSIBLE_PARTIES: &str = "responsible_parties";
    pub const RESPONSIBLE_PARTIES_SKIPPED: &str = "responsible_parties.skipped";
    pub const INSURANCE_CARRIERS: &str = "insurance_carriers";
    pub const INSURANCE_CARRIERS_SKIPPED: &str = "insurance_carriers.skipped";
    pub const INSURANCE_PLANS: &str = "insurance_plans";
    pub const INSURANCE_PLANS_SKIPPED: &str = "insurance_plans.skipped";
    pub const INSURANCE_PLAN_FREQUENCY_LIMITS: &str = "insurance_plan_frequency_limits";
    pub const INSURANCE_PLAN_CATEGORY_COINSURANCE: &str = "insurance_plan_category_coinsurance";
    pub const PATIENT_COVERAGES: &str = "patient_coverages";
    pub const PATIENT_COVERAGES_SKIPPED: &str = "patient_coverages.skipped";
    pub const BENEFIT_ACCUMULATOR_ADJUSTMENTS: &str = "benefit_accumulator_adjustments";
    pub const APPOINTMENT_TYPES: &str = "appointment_types";
    pub const APPOINTMENT_TYPES_SKIPPED: &str = "appointment_types.skipped";
    pub const AVAILABILITY_RULES: &str = "availability_rules";
    pub const AVAILABILITY_BLOCKOUTS: &str = "availability_blockouts";
    pub const AVAILABILITY_SKIPPED: &str = "availability.skipped";
    pub const APPOINTMENTS: &str = "appointments";
    pub const APPOINTMENTS_SKIPPED: &str = "appointments.skipped";
    pub const APPOINTMENT_ITEMS: &str = "appointment_items";
    pub const PROCEDURES: &str = "procedures";
    pub const PROCEDURES_SKIPPED: &str = "procedures.skipped";
    pub const TREATMENT_PLANS: &str = concat!("treatment", "_plans");
    pub const TREATMENT_PLANS_SKIPPED: &str = concat!("treatment", "_plans.skipped");
    pub const TREATMENT_PLAN_ITEMS: &str = concat!("treatment", "_plan_items");
    pub const TREATMENT_PLAN_ITEMS_SKIPPED: &str = concat!("treatment", "_plan_items.skipped");
    pub const CLINICAL_NOTES: &str = "clinical_notes";
    pub const CLINICAL_NOTES_SKIPPED: &str = "clinical_notes.skipped";
    pub const PERIO_EXAMS: &str = "perio_exams";
    pub const PERIO_EXAMS_SKIPPED: &str = "perio_exams.skipped";
    pub const PERIO_READINGS: &str = "perio_readings";
    pub const DOCUMENTS: &str = "documents";
    pub const DOCUMENTS_SKIPPED: &str = "documents.skipped";
    pub const DOCUMENTS_LEGACY_REFERENCES: &str = "documents.legacy_references";
    pub const OPENING_BALANCES: &str = "opening_balances";
    pub const OPENING_BALANCES_SKIPPED: &str = "opening_balances.skipped";
    pub const OPENING_BALANCE_CENTS: &str = "opening_balances.total_cents";
    pub const OPENING_BALANCE_POSITIVE_CENTS: &str = "opening_balances.positive_cents";
    pub const OPENING_BALANCE_CREDIT_CENTS: &str = "opening_balances.credit_cents";
    pub const HISTORICAL_LEDGER_LINES: &str = "historical_ledger_lines";
    pub const HISTORICAL_LEDGER_LINES_SKIPPED: &str = "historical_ledger_lines.skipped";
    pub const HISTORICAL_LEDGER_DEBIT_CENTS: &str = "historical_ledger_lines.debit_cents";
    pub const HISTORICAL_LEDGER_CREDIT_CENTS: &str = "historical_ledger_lines.credit_cents";
    pub const HISTORICAL_CLAIMS: &str = "historical_claims";
    pub const HISTORICAL_CLAIMS_SKIPPED: &str = "historical_claims.skipped";
    pub const RECALL_TYPES: &str = "recall_types";
    pub const RECALL_TYPES_SKIPPED: &str = "recall_types.skipped";
    pub const PATIENT_RECALLS: &str = "patient_recalls";
    pub const PATIENT_RECALLS_SKIPPED: &str = "patient_recalls.skipped";
    pub const TERMINATIONS_PROVIDERS: &str = "terminations.providers";
    pub const TERMINATIONS_OPERATORIES: &str = "terminations.operatories";
    pub const EXCEPTIONS: &str = "exceptions";
    pub const DATE_FALLBACKS: &str = "date_fallbacks";
    pub const EXTERNAL_IDENTIFIERS: &str = "external_identifiers";
}

#[derive(Debug)]
pub enum BundleError {
    OutputExists(PathBuf),
    MissingManifest(PathBuf),
    MissingFile(String),
    UnknownManifestFile(String),
    UnlistedBundleFile(String),
    UnsupportedFormatVersion(u32),
    InvalidField {
        file: String,
        line: Option<usize>,
        detail: String,
    },
    ChecksumMismatch {
        file: String,
        expected: String,
        actual: String,
    },
    RowCountMismatch {
        file: String,
        expected: u64,
        actual: u64,
    },
    UnknownTimezone(String),
    CutoffNotInPast {
        cutoff_on: String,
        practice_today: String,
    },
    Io(std::io::Error),
    Database(DbError),
    Command(CommandError),
}

impl fmt::Display for BundleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BundleError::OutputExists(path) => {
                write!(
                    formatter,
                    "output database already exists: {}",
                    path.display()
                )
            }
            BundleError::MissingManifest(path) => {
                write!(formatter, "missing bundle manifest: {}", path.display())
            }
            BundleError::MissingFile(name) => {
                write!(formatter, "missing required bundle file: {name}")
            }
            BundleError::UnknownManifestFile(name) => {
                write!(formatter, "manifest lists unknown bundle file: {name}")
            }
            BundleError::UnlistedBundleFile(name) => {
                write!(formatter, "bundle directory contains unlisted file: {name}")
            }
            BundleError::UnsupportedFormatVersion(version) => {
                write!(
                    formatter,
                    "unsupported interchange format_version {version} (expected {FORMAT_VERSION} or {FORMAT_VERSION_V2})"
                )
            }
            BundleError::InvalidField { file, line, detail } => match line {
                Some(line_number) => write!(formatter, "{file}:{line_number}: {detail}"),
                None => write!(formatter, "{file}: {detail}"),
            },
            BundleError::ChecksumMismatch {
                file,
                expected,
                actual,
            } => write!(
                formatter,
                "{file}: sha256 mismatch (manifest {expected}, actual {actual})"
            ),
            BundleError::RowCountMismatch {
                file,
                expected,
                actual,
            } => write!(
                formatter,
                "{file}: row count mismatch (manifest {expected}, actual {actual})"
            ),
            BundleError::UnknownTimezone(zone) => write!(formatter, "unknown timezone: {zone}"),
            BundleError::CutoffNotInPast {
                cutoff_on,
                practice_today,
            } => write!(
                formatter,
                "manifest cutoff_on {cutoff_on} must be before practice today {practice_today}"
            ),
            BundleError::Io(failure) => write!(formatter, "io error: {failure}"),
            BundleError::Database(failure) => write!(formatter, "database error: {failure}"),
            BundleError::Command(failure) => write!(formatter, "command error: {failure:?}"),
        }
    }
}

impl std::error::Error for BundleError {}

impl From<std::io::Error> for BundleError {
    fn from(value: std::io::Error) -> Self {
        BundleError::Io(value)
    }
}

impl From<DbError> for BundleError {
    fn from(value: DbError) -> Self {
        BundleError::Database(value)
    }
}

impl From<CommandError> for BundleError {
    fn from(value: CommandError) -> Self {
        BundleError::Command(value)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub counts: BTreeMap<String, i64>,
}

impl Summary {
    pub fn add(&mut self, key: &str, amount: i64) {
        *self.counts.entry(key.to_string()).or_insert(0) += amount;
    }

    pub fn merge(&mut self, other: Summary) {
        for (key, value) in other.counts {
            *self.counts.entry(key).or_insert(0) += value;
        }
    }

    pub fn count(&self, key: &str) -> i64 {
        self.counts.get(key).copied().unwrap_or(0)
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (key, value) in &self.counts {
            writeln!(formatter, "{key}: {value}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportException {
    pub category: String,
    pub source_table: String,
    pub source_id: String,
    pub reason: String,
}

impl ImportException {
    pub(super) fn new(
        category: &str,
        source_table: &str,
        source_id: &str,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            category: category.to_string(),
            source_table: source_table.to_string(),
            source_id: source_id.to_string(),
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleImportResult {
    pub source_system: String,
    pub source_version: String,
    pub summary: Summary,
    pub exceptions: Vec<ImportException>,
    pub exception_report_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFileEntry {
    pub sha256: String,
    pub rows: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub format_version: u32,
    pub source_system: String,
    pub source_version: String,
    pub exported_at: String,
    #[serde(default)]
    pub cutoff_on: Option<String>,
    pub files: BTreeMap<String, ManifestFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingRow {
    pub source_id: String,
    pub street: String,
    pub city: String,
    pub region: String,
    pub postal_code: String,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeRow {
    pub source_id: String,
    pub building_source_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_fee_schedule_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PracticeFile {
    pub name: String,
    pub timezone: String,
    pub buildings: Vec<BuildingRow>,
    pub offices: Vec<OfficeRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_fee_schedule_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcedureCodeRow {
    pub code: String,
    #[serde(default)]
    pub chart_effect: Option<String>,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_category: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeScheduleRow {
    pub source_id: String,
    pub name: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeRow {
    pub fee_schedule_source_id: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub office_source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_source_id: Option<String>,
    pub effective_from: String,
    pub amount_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderOfficeMembership {
    pub office_source_id: String,
    pub effective_from: String,
    #[serde(default)]
    pub effective_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRow {
    pub source_id: String,
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
    pub offices: Vec<ProviderOfficeMembership>,
    #[serde(default)]
    pub terminated_on: Option<String>,
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_schedule_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatoryRow {
    pub source_id: String,
    pub office_source_id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub terminated_on: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdditionalExternalId {
    pub entity_type: String,
    pub raw_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientRow {
    pub source_id: String,
    pub first_name: String,
    pub last_name: String,
    #[serde(default)]
    pub preferred_name: Option<String>,
    #[serde(default)]
    pub birth_date: Option<String>,
    #[serde(default)]
    pub sex: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    pub home_office_source_id: String,
    #[serde(default)]
    pub provider_of_record_source_id: Option<String>,
    #[serde(default)]
    pub chart_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_schedule_override_source_id: Option<String>,
    #[serde(default)]
    pub additional_external_ids: Vec<AdditionalExternalId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponsiblePartyRow {
    pub patient_source_id: String,
    pub guarantor_patient_source_id: String,
    #[serde(default)]
    pub effective_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppointmentTypeRow {
    pub source_id: String,
    pub name: String,
    pub color: String,
    pub is_hidden: bool,
    pub is_emergency: bool,
    #[serde(default)]
    pub provider_role: Option<String>,
    #[serde(default)]
    pub default_minutes: Option<i64>,
    #[serde(default)]
    pub exam_minutes: Option<i64>,
    #[serde(default)]
    pub procedure_code: Option<String>,
    #[serde(default)]
    pub operatory_source_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityRuleRow {
    pub kind: String,
    pub office_source_id: String,
    #[serde(default)]
    pub provider_source_id: Option<String>,
    #[serde(default)]
    pub operatory_source_id: Option<String>,
    #[serde(default)]
    pub weekday: Option<i64>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub effective_from: Option<String>,
    #[serde(default)]
    pub effective_to: Option<String>,
    #[serde(default)]
    pub repeat_weeks: Option<i64>,
    pub start_local: String,
    pub end_local: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSegmentRow {
    pub role: String,
    pub provider_source_id: String,
    pub offset_minutes: i64,
    pub duration_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppointmentEventRow {
    #[serde(rename = "type")]
    pub event_type: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppointmentRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub office_source_id: String,
    #[serde(default)]
    pub operatory_source_id: Option<String>,
    #[serde(default)]
    pub appointment_type_source_id: Option<String>,
    pub starts_local: String,
    pub duration_minutes: i64,
    pub status: String,
    pub confirmation: String,
    pub flow: String,
    #[serde(default)]
    pub provider_segments: Vec<ProviderSegmentRow>,
    pub events: Vec<AppointmentEventRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedProcedureRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub office_source_id: String,
    pub provider_source_id: String,
    pub code: String,
    pub service_date: String,
    #[serde(default)]
    pub tooth: Option<String>,
    #[serde(default)]
    pub surfaces: Option<String>,
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub alloy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_cents: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appointment_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningBalanceRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub balance_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoricalLedgerLineRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub occurred_on: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoricalClaimRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub carrier_name: String,
    pub service_date: String,
    #[serde(default)]
    pub submitted_on: Option<String>,
    pub status: String,
    pub billed_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallTypeRow {
    pub source_id: String,
    pub name: String,
    pub interval_months: i64,
    pub trigger_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientRecallRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub recall_type_source_id: String,
    #[serde(default)]
    pub interval_months_override: Option<i64>,
    pub disabled: bool,
    #[serde(default)]
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InsuranceCarrierRow {
    pub source_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanFrequencyLimitRow {
    pub category: String,
    pub max_count: i64,
    pub window_months: i64,
    pub same_tooth: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanCategoryCoinsuranceRow {
    pub category: String,
    pub coinsurance_percent: i64,
    pub deductible_applies: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InsurancePlanRow {
    pub source_id: String,
    pub carrier_source_id: String,
    pub name: String,
    pub deductible_kind: String,
    #[serde(default)]
    pub deductible_cents: Option<i64>,
    pub coinsurance_kind: String,
    #[serde(default)]
    pub coinsurance_percent: Option<i64>,
    pub annual_max_kind: String,
    #[serde(default)]
    pub annual_max_cents: Option<i64>,
    #[serde(default)]
    pub family_annual_max_cents: Option<i64>,
    pub benefit_year_start_month: i64,
    pub is_medicaid: bool,
    pub plan_kind: String,
    #[serde(default)]
    pub monthly_capitation_cents: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_schedule_source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_fee_schedule_source_id: Option<String>,
    #[serde(default)]
    pub frequency_limits: Vec<PlanFrequencyLimitRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub category_coinsurance: Vec<PlanCategoryCoinsuranceRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenefitAccumulatorAdjustmentRow {
    pub scope: String,
    pub benefit_year_start: String,
    pub used_cents: i64,
    pub source: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientCoverageRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub insurance_plan_source_id: String,
    pub subscriber_patient_source_id: String,
    pub subscriber_relationship: String,
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub group_number: Option<String>,
    pub ordinal: String,
    pub effective_from: String,
    #[serde(default)]
    pub effective_to: Option<String>,
    #[serde(default)]
    pub accumulator_adjustments: Vec<BenefitAccumulatorAdjustmentRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreatmentPlanItemRow {
    pub source_id: String,
    pub code: String,
    pub phase: i64,
    #[serde(default)]
    pub tooth: Option<String>,
    #[serde(default)]
    pub surfaces: Option<String>,
    pub status: String,
    #[serde(default)]
    pub presented_on: Option<String>,
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub alloy: Option<String>,
    #[serde(default)]
    pub appointment_source_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreatmentPlanRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub label: String,
    #[serde(default)]
    pub presented_on: Option<String>,
    pub items: Vec<TreatmentPlanItemRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClinicalNoteRow {
    pub source_id: String,
    pub patient_source_id: String,
    #[serde(default)]
    pub authored_at: Option<String>,
    #[serde(default)]
    pub author_name: Option<String>,
    pub kind: String,
    pub body: String,
    pub signed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerioReadingRow {
    pub tooth: i64,
    pub site: String,
    #[serde(default)]
    pub depth_mm: Option<i64>,
    #[serde(default)]
    pub recession_mm: Option<i64>,
    #[serde(default)]
    pub bleeding: Option<bool>,
    #[serde(default)]
    pub suppuration: Option<bool>,
    #[serde(default)]
    pub mobility: Option<i64>,
    #[serde(default)]
    pub furcation: Option<i64>,
    #[serde(default)]
    pub mgj_mm: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerioExamRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub exam_on: String,
    pub finished: bool,
    pub readings: Vec<PerioReadingRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentRow {
    pub source_id: String,
    pub patient_source_id: String,
    pub kind: String,
    pub media_type: String,
    pub relative_path: String,
    pub checksum: String,
    #[serde(default)]
    pub acquired_on: Option<String>,
    #[serde(default)]
    pub teeth: Vec<String>,
    #[serde(default)]
    pub provider_source_id: Option<String>,
    #[serde(default)]
    pub procedure_source_id: Option<String>,
    #[serde(default)]
    pub legacy_reference: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedAccountBalance {
    pub patient_source_id: String,
    pub balance_cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationCounts {
    pub active_patients: i64,
    pub responsible_parties: i64,
    pub active_coverages: i64,
    pub future_scheduled_appointments: i64,
    pub open_claims: i64,
    pub active_treatment_plans: i64,
    pub perio_exams: i64,
    pub documents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationTotalsFile {
    pub positive_ar_cents: i64,
    pub patient_credit_cents: i64,
    pub net_ar_cents: i64,
    pub open_claim_billed_cents: i64,
    pub counts: ReconciliationCounts,
    pub account_balances: Vec<ExpectedAccountBalance>,
    pub accounted_exceptions: BTreeMap<String, i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedBundle {
    pub manifest: BundleManifest,
    pub practice: PracticeFile,
    pub procedure_codes: Vec<ProcedureCodeRow>,
    pub fee_schedules: Vec<FeeScheduleRow>,
    pub fees: Vec<FeeRow>,
    pub providers: Vec<ProviderRow>,
    pub operatories: Vec<OperatoryRow>,
    pub patients: Vec<PatientRow>,
    pub responsible_parties: Vec<ResponsiblePartyRow>,
    pub insurance_carriers: Vec<InsuranceCarrierRow>,
    pub insurance_plans: Vec<InsurancePlanRow>,
    pub patient_coverages: Vec<PatientCoverageRow>,
    pub appointment_types: Vec<AppointmentTypeRow>,
    pub availability_rules: Vec<AvailabilityRuleRow>,
    pub appointments: Vec<AppointmentRow>,
    pub completed_procedures: Vec<CompletedProcedureRow>,
    pub plans: Vec<TreatmentPlanRow>,
    pub clinical_notes: Vec<ClinicalNoteRow>,
    pub perio_exams: Vec<PerioExamRow>,
    pub documents: Vec<DocumentRow>,
    pub opening_balances: Vec<OpeningBalanceRow>,
    pub historical_ledger_lines: Vec<HistoricalLedgerLineRow>,
    pub historical_claims: Vec<HistoricalClaimRow>,
    pub recall_types: Vec<RecallTypeRow>,
    pub patient_recalls: Vec<PatientRecallRow>,
    pub exceptions: Vec<ImportException>,
    pub reconciliation_totals: Option<ReconciliationTotalsFile>,
}

pub(crate) fn exception_report_path(db_path: &Path) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(".exceptions.tsv");
    PathBuf::from(name)
}

pub(crate) fn format_exceptions_tsv(exceptions: &[ImportException]) -> String {
    let mut out = String::from("category\tsource_table\tsource_id\treason\n");
    for exception in exceptions {
        out.push_str(&tsv_cell(&exception.category));
        out.push('\t');
        out.push_str(&tsv_cell(&exception.source_table));
        out.push('\t');
        out.push_str(&tsv_cell(&exception.source_id));
        out.push('\t');
        out.push_str(&tsv_cell(&exception.reason));
        out.push('\n');
    }
    out
}

fn tsv_cell(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\t' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect()
}
