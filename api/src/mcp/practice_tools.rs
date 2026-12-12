use std::collections::BTreeSet;

use prakari::api_clients::{self, AuthenticatedApiClient};
use prakari::chart_state::{self, ChartEntryStream};
use prakari::clinical::{self, ClinicalFindingsQuery};
use prakari::commands::Reader;
use prakari::dates::{SqlDate, date_text, local_datetime_text, parse_date};
use prakari::day_book::{self, DayBookError};
use prakari::day_sheet;
use prakari::db::Db;
use prakari::estimates;
use prakari::fee_catalog;
use prakari::finding_types::FindingType;
use prakari::history::{self, AllergyStatus, HistoryRecord};
use prakari::labs;
use prakari::lists;
use prakari::local_time::{self, ZoneError};
use prakari::notes;
use prakari::organization;
use prakari::patients::{self, PeopleTextQuery, PersonQuery};
use prakari::perio;
use prakari::permissions::Permission;
use prakari::practice_preferences;
use prakari::prescriptions;
use prakari::procedure_codes;
use prakari::receipts;
use prakari::referral_sources;
use prakari::referrals;
use prakari::registration;
use prakari::reports::catalog::{self, DAY_END_REPORTS, REPORTS};
use prakari::reports::model::{
    Cell, Column, ColumnKind, PeriodName, Report, ReportDef, ReportError, ReportRequest,
};
use prakari::schedule;
use prakari::tasks::{self, TaskFilter, TaskState};
use prakari::waitlist_policy;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::auth::{caller_holds_all, caller_holds_any};
use crate::mcp::protocol::McpToolSpec;
use crate::mcp::session::{
    DEFAULT_OVERRIDE_DURATION_MINUTES, MAX_OVERRIDE_DURATION_MINUTES, McpSessionContext,
    McpSessionError, PhiDisclosureMode, attach_phi_metadata, finalize_phi_payload,
    format_name_for_mode, mask_birth_date, mask_chart_number, mask_identifier, sanitize_phi_value,
};
use crate::mcp::tools::{
    RegisteredTool, ToolCallError, map_command_error, parse_args, read_annotations, require_gate,
    write_annotations,
};
use crate::store::Store;

pub const OVERVIEW_ANY_PERMS: &[Permission] = &[
    Permission::ReportProduction,
    Permission::ReportFinancial,
    Permission::ScheduleView,
];

pub const REPORT_ANY_PERMS: &[Permission] = &[
    Permission::ReportOwnProduction,
    Permission::ReportProduction,
    Permission::ReportFinancial,
    Permission::ClaimView,
    Permission::ScheduleView,
    Permission::ChartView,
    Permission::MoneyViewLedger,
    Permission::SecurityAuditView,
];

pub const CLINICAL_ANY_PERMS: &[Permission] = &[Permission::ChartView, Permission::NoteView];

pub fn practice_tool_any_permissions(tool_name: &str) -> &'static [Permission] {
    match tool_name {
        "get_practice_overview" => OVERVIEW_ANY_PERMS,
        "list_practice_reports" | "run_practice_report" => REPORT_ANY_PERMS,
        "get_patient_clinical_record" => CLINICAL_ANY_PERMS,
        _ => &[],
    }
}

pub fn registered_practice_tools() -> Vec<RegisteredTool> {
    vec![
        RegisteredTool {
            spec: McpToolSpec {
                name: "set_session_phi_mode",
                description: "Change the PHI disclosure mode for the active MCP session (requires Mcp-Session-Id from initialize). Every session starts in HIPAA-sanitized mode (patient initials only, masked identifiers, clinical notes withheld). NEVER call this with 'first_last_initial' or 'full' unless the doctor explicitly confirmed the override in the current conversation. Overrides auto-expire (default 30 min, max 60 min) and reset on DELETE /mcp.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["mode"],
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["sanitized", "first_last_initial", "full"]
                        },
                        "confirmed_by_doctor": {
                            "type": "boolean",
                            "description": "Must be true when elevating to first_last_initial or full."
                        },
                        "reason": {
                            "type": "string",
                            "description": "Non-blank reason required when elevating above sanitized mode."
                        },
                        "duration_minutes": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": MAX_OVERRIDE_DURATION_MINUTES
                        }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::PatientView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_practice_overview",
                description: "Read non-PHI practice context: practice name, timezone, offices (with ULIDs and local dates), active providers, operatories, appointment types (when schedule.view held), analytics goals, and optional catalogs (labs, insurance_plans, fee_schedules, procedure_codes, referral_sources). Call this first to discover office and provider IDs.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "include_catalogs": {
                            "type": "array",
                            "items": {
                                "type": "string",
                                "enum": ["labs", "insurance_plans", "fee_schedules", "procedure_codes", "referral_sources"]
                            }
                        }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "list_practice_reports",
                description: "List practice reports the caller is authorized to run, including report names, groups, default periods, supported filters, group_by options, and whether each report contains PHI columns. Call before run_practice_report.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "group": {
                            "type": "string",
                            "enum": ["production", "money", "insurance", "schedule", "clinical", "worklist", "security"]
                        }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "run_practice_report",
                description: "Run any authorized Prakari catalog report (e.g., production, production_collections, provider_collections, provider_productivity, ar_aging, outstanding_claims, write_offs, contracted_fees, accounting_summary, case_acceptance, hygiene, schedule_utilization, no_shows, new_patients, patient_retention, recall_completion, recall_outreach, denials, payer_variance, aged_unbilled, credit_balances, unapplied_payments, payment_plans, lab_cases, referrals, overdue_tasks, clinical_quality, close_exceptions, close_history, month_close). Money values are integer cents; percentages are integer basis points (10000 = 100%). Automatically redacts PHI columns when the caller lacks patient.view, and applies HIPAA session sanitization when patient.view is held.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["report"],
                    "properties": {
                        "report": { "type": "string" },
                        "period": {
                            "type": "string",
                            "enum": ["this_month", "last_month", "this_quarter", "last_quarter", "this_year", "last_year", "trailing_90_days", "last_6_months", "last_12_months"]
                        },
                        "from": { "type": "string", "description": "YYYY-MM-DD start date (requires to)" },
                        "to": { "type": "string", "description": "YYYY-MM-DD end date (requires from)" },
                        "office_id": { "type": "string" },
                        "provider_id": { "type": "string" },
                        "carrier_id": { "type": "string" },
                        "appointment_type_id": { "type": "string" },
                        "weekday": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "user_id": { "type": "string" },
                        "procedure_code_id": { "type": "string" },
                        "min_days": { "type": "integer", "minimum": 0, "maximum": 3650 },
                        "group_by": { "type": "string" },
                        "drill": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 250 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "list_clinical_findings",
                description: "List patients diagnosed with clinical findings (caries, fracture, periapical lesion, defective restoration, impacted, unerupted, condition_other) and/or periodontal staging diagnoses on a specific date (defaults to today) or date range. Patient names follow the session HIPAA disclosure mode (initials by default).",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "date": { "type": "string", "description": "YYYY-MM-DD single day (defaults to today if from/to omitted)" },
                        "from": { "type": "string", "description": "YYYY-MM-DD start date (requires to)" },
                        "to": { "type": "string", "description": "YYYY-MM-DD end date (requires from)" },
                        "office_id": { "type": "string" },
                        "finding_type": { "type": "string", "description": "Optional specific finding type (e.g., caries, fracture, periapical_lesion, defective_restoration, impacted, unerupted, condition_other)" },
                        "conditions_only": { "type": "boolean", "description": "Default true: return diagnostic conditions rather than existing restorations/missing teeth." },
                        "include_perio_diagnoses": { "type": "boolean", "description": "Default true: include staged periodontitis diagnoses." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ChartView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_day_schedule",
                description: "Read an office's daily schedule (day book) for a local date, including operatories, appointments, utilization, scheduled production vs goal, blockouts, lab status, and visit flags. Patient names follow the session HIPAA disclosure mode (initials by default); clinical alerts require chart.view; balances require money.view_ledger.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "date": { "type": "string", "description": "YYYY-MM-DD in the office's building timezone (defaults to today)" },
                        "provider_id": { "type": "string" },
                        "operatory_id": { "type": "string" },
                        "status": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 250 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_day_sheet",
                description: "Read an office's non-PHI financial day sheet for a building day: production by provider, adjustments, collections by tender, refunds, deposits, reversals/corrections, net production, undeposited funds, and period-closed status.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "date": { "type": "string", "description": "YYYY-MM-DD in the office's building timezone (defaults to today)" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ReportProduction, Permission::ReportFinancial],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "search_patients",
                description: "Search active patients by name or chart number (query), or exact first_name + last_name (+ optional birth_date YYYY-MM-DD). Returns patient_id and chart_id ULIDs for downstream patient tools. Names, DOB, and chart numbers follow the session HIPAA disclosure mode (initials/year/masked by default). Next visit requires schedule.view.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "query": { "type": "string", "description": "Substring matching patient name or chart number" },
                        "first_name": { "type": "string" },
                        "last_name": { "type": "string" },
                        "birth_date": { "type": "string", "description": "YYYY-MM-DD" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::PatientView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_patient_ledger",
                description: "Read a patient's financial ledger: total balance, patient-due vs insurance-pending vs write-off split, credit balance, active payment plan, pending claims, uncharged procedures, and bounded recent ledger entries.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["patient_id"],
                    "properties": {
                        "patient_id": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::MoneyViewLedger],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_patient_clinical_record",
                description: "Read selected clinical sections for a patient/chart: medical_history, perio, procedures, prescriptions, referrals (require chart.view), and notes (requires note.view; free-text clinical note bodies are withheld unless session PHI mode is elevated to full). Sections the caller lacks permission for are listed in withheld_sections.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "patient_id": { "type": "string" },
                        "chart_id": { "type": "string" },
                        "sections": {
                            "type": "array",
                            "items": {
                                "type": "string",
                                "enum": ["medical_history", "perio", "procedures", "prescriptions", "referrals", "notes"]
                            }
                        },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "list_staff_tasks",
                description: "List follow-up staff tasks across permitted offices with filters for status, overdue, unassigned, due date, or patient. Filtering by patient_id or viewing patient names requires patient.view (names follow session HIPAA disclosure mode).",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "status": { "type": "string", "enum": ["open", "snoozed", "completed", "cancelled"] },
                        "overdue_only": { "type": "boolean" },
                        "unassigned": { "type": "boolean" },
                        "due_on_or_before": { "type": "string", "description": "YYYY-MM-DD" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "list_schedule_queues",
                description: "Read real-time operational schedule queues: waitlist (office-scoped), cancelled_visits (unrebooked cancellations), short_notice (ASAP appointments), or lab_deliveries (open lab cases by delivery date). Patient names follow session HIPAA disclosure mode and are omitted without patient.view.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["queue"],
                    "properties": {
                        "queue": {
                            "type": "string",
                            "enum": ["waitlist", "cancelled_visits", "short_notice", "lab_deliveries"]
                        },
                        "office_id": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetSessionPhiModeArgs {
    mode: String,
    #[serde(default)]
    confirmed_by_doctor: Option<bool>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    duration_minutes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPracticeOverviewArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    include_catalogs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListPracticeReportsArgs {
    #[serde(default)]
    group: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunPracticeReportArgs {
    report: String,
    #[serde(default)]
    period: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    carrier_id: Option<String>,
    #[serde(default)]
    appointment_type_id: Option<String>,
    #[serde(default)]
    weekday: Option<String>,
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    procedure_code_id: Option<String>,
    #[serde(default)]
    min_days: Option<u32>,
    #[serde(default)]
    group_by: Option<String>,
    #[serde(default)]
    drill: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListClinicalFindingsArgs {
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    finding_type: Option<String>,
    #[serde(default)]
    conditions_only: Option<bool>,
    #[serde(default)]
    include_perio_diagnoses: Option<bool>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetDayScheduleArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    operatory_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetDaySheetArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchPatientsArgs {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    birth_date: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPatientLedgerArgs {
    patient_id: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPatientClinicalRecordArgs {
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    chart_id: Option<String>,
    #[serde(default)]
    sections: Vec<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListStaffTasksArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    overdue_only: Option<bool>,
    #[serde(default)]
    unassigned: Option<bool>,
    #[serde(default)]
    due_on_or_before: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListScheduleQueuesArgs {
    queue: String,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

fn require_gate_any(
    db: &Db,
    client: &AuthenticatedApiClient,
    any_of: &[Permission],
    office_id: Option<&str>,
) -> Result<(), ToolCallError> {
    let allowed = caller_holds_any(db, client, any_of, office_id)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !allowed {
        return Err(ToolCallError::Forbidden(
            "Caller lacks required permission or office scope.".to_string(),
        ));
    }
    Ok(())
}

fn clean_opt(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn resolve_single_office<'a>(
    db: &Db,
    client: &'a AuthenticatedApiClient,
    requested: Option<&'a str>,
) -> Result<String, ToolCallError> {
    if let Some(office) = clean_opt(requested) {
        return Ok(office.to_string());
    }
    if let Some(bound) = client.office_id.as_deref() {
        return Ok(bound.to_string());
    }
    let offices =
        organization::list_offices(db).map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if offices.len() == 1 {
        return Ok(offices[0].id.clone());
    }
    Err(ToolCallError::InvalidParams(
        "office_id is required when the practice has multiple offices and the token is not scoped to one office.".to_string(),
    ))
}

fn find_report_def(name: &str) -> Option<&'static ReportDef> {
    REPORTS
        .iter()
        .chain(DAY_END_REPORTS.iter())
        .copied()
        .find(|def| def.name == name)
}

fn report_may_contain_phi(def: &ReportDef) -> bool {
    def.row_audit_table.is_some()
        || matches!(
            def.name,
            "ar_aging"
                | "case_acceptance"
                | "production_collections"
                | "provider_collections"
                | "patient_audit"
        )
}

fn map_report_error(err: ReportError) -> ToolCallError {
    match err {
        ReportError::Command(cmd) => map_command_error(cmd),
        ReportError::NotFound => ToolCallError::Forbidden(
            "Report is unavailable or caller lacks required permission.".to_string(),
        ),
        ReportError::InvalidDate => ToolCallError::InvalidParams(
            "Invalid date range (from must be on or before to).".to_string(),
        ),
        ReportError::MissingDate(name) => ToolCallError::InvalidParams(format!(
            "Explicit date range requires both from and to (missing {name})."
        )),
        ReportError::Invalid(filter) => ToolCallError::InvalidParams(format!(
            "Filter '{filter}' is not supported or has an invalid value for this report."
        )),
    }
}

pub async fn execute_practice_tool_async(
    store: &Store,
    client: AuthenticatedApiClient,
    session: &McpSessionContext,
    tool_name: &str,
    args_value: Value,
) -> Option<Result<Value, ToolCallError>> {
    if tool_name != "run_practice_report" {
        return None;
    }
    Some(run_practice_report_async(store, client, session.mode, args_value).await)
}

pub fn execute_practice_tool(
    db: &Db,
    client: &AuthenticatedApiClient,
    session: &McpSessionContext,
    tool_name: &str,
    args_value: Value,
) -> Option<Result<Value, ToolCallError>> {
    match tool_name {
        "set_session_phi_mode" => Some(run_set_session_phi_mode(db, client, session, args_value)),
        "get_practice_overview" => Some(run_get_practice_overview(db, client, args_value)),
        "list_practice_reports" => Some(run_list_practice_reports(db, client, args_value)),
        "run_practice_report" => Some(run_practice_report_sync(
            db,
            client,
            session.mode,
            args_value,
        )),
        "list_clinical_findings" => Some(run_list_clinical_findings(
            db,
            client,
            session.mode,
            args_value,
        )),
        "get_day_schedule" => Some(run_get_day_schedule(db, client, session.mode, args_value)),
        "get_day_sheet" => Some(run_get_day_sheet(db, client, args_value)),
        "search_patients" => Some(run_search_patients(db, client, session.mode, args_value)),
        "get_patient_ledger" => Some(run_get_patient_ledger(db, client, session.mode, args_value)),
        "get_patient_clinical_record" => Some(run_get_patient_clinical_record(
            db,
            client,
            session.mode,
            args_value,
        )),
        "list_staff_tasks" => Some(run_list_staff_tasks(db, client, session.mode, args_value)),
        "list_schedule_queues" => Some(run_list_schedule_queues(
            db,
            client,
            session.mode,
            args_value,
        )),
        _ => None,
    }
}

fn run_set_session_phi_mode(
    db: &Db,
    client: &AuthenticatedApiClient,
    session: &McpSessionContext,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: SetSessionPhiModeArgs = parse_args("set_session_phi_mode", args_value)?;
    // Explicitly allowed for sandbox read-only tokens (writes = false), but requires patient.view.
    require_gate(db, client, &[Permission::PatientView], None, false)?;

    let Some(mode) = PhiDisclosureMode::parse(&args.mode) else {
        return Err(ToolCallError::InvalidParams(format!(
            "Invalid mode '{}'. Expected 'sanitized', 'first_last_initial', or 'full'.",
            args.mode
        )));
    };

    let reason = clean_opt(args.reason.as_deref()).map(ToString::to_string);
    if mode != PhiDisclosureMode::Sanitized {
        if args.confirmed_by_doctor != Some(true) {
            return Err(ToolCallError::DomainRefusal {
                code: "doctor_confirmation_required",
                message: "Elevating session PHI disclosure requires confirmed_by_doctor: true after explicit confirmation from the doctor in the current conversation.".to_string(),
            });
        }
        if reason.is_none() {
            return Err(ToolCallError::InvalidParams(
                "A non-blank 'reason' is required when elevating session PHI disclosure mode."
                    .to_string(),
            ));
        }
    }

    let duration_minutes = match args.duration_minutes {
        None => DEFAULT_OVERRIDE_DURATION_MINUTES,
        Some(0) => {
            return Err(ToolCallError::InvalidParams(
                "duration_minutes must be between 1 and 60.".to_string(),
            ));
        }
        Some(n) if n > MAX_OVERRIDE_DURATION_MINUTES => {
            return Err(ToolCallError::InvalidParams(format!(
                "duration_minutes cannot exceed {MAX_OVERRIDE_DURATION_MINUTES}."
            )));
        }
        Some(n) => n,
    };

    let Some(session_id) = session.session_id.as_deref() else {
        return Err(ToolCallError::DomainRefusal {
            code: "session_required",
            message: "An active Mcp-Session-Id from initialize is required to override session PHI disclosure mode.".to_string(),
        });
    };

    let update = session
        .store
        .set_mode(session_id, &client.id, mode, reason, duration_minutes)
        .map_err(|err| match err {
            McpSessionError::SessionRequired | McpSessionError::SessionNotFound => {
                ToolCallError::DomainRefusal {
                    code: "session_required",
                    message:
                        "MCP session is missing or expired. Call initialize to start a new session."
                            .to_string(),
                }
            }
            McpSessionError::ClientMismatch => ToolCallError::Forbidden(
                "Mcp-Session-Id does not belong to this API client.".to_string(),
            ),
        })?;

    let audit_path = format!("/mcp/session/phi_mode/{}", update.mode.as_str());
    let _ = api_clients::record_api_client_log(db, &client.id, "POST", &audit_path, 200, false);

    Ok(json!({
        "session_id": update.session_id,
        "phi_disclosure_mode": update.mode.as_str(),
        "phi_sanitized": update.mode.is_sanitized(),
        "reason": update.reason,
        "expires_in_seconds": update.expires_in_seconds,
    }))
}

pub(crate) fn build_practice_overview(
    db: &Db,
    client: &AuthenticatedApiClient,
    requested_office: Option<&str>,
    include_catalogs: &[String],
) -> Result<Value, ToolCallError> {
    let target_office = clean_opt(requested_office).or(client.office_id.as_deref());
    require_gate_any(db, client, OVERVIEW_ANY_PERMS, target_office)?;

    let summary = organization::practice_summary(db)
        .map_err(|err| ToolCallError::Internal(format!("practice summary: {err:?}")))?;
    let all_offices =
        organization::list_offices(db).map_err(|err| ToolCallError::Internal(err.to_string()))?;

    let reader = Reader {
        user_id: &client.acting_user_id,
    };

    let mut offices_json = Vec::new();
    let mut matched_requested = target_office.is_none();
    for office in all_offices {
        if let Some(filter_id) = target_office
            && office.id != filter_id
        {
            continue;
        }
        if !caller_holds_any(db, client, OVERVIEW_ANY_PERMS, Some(&office.id))
            .map_err(|err| ToolCallError::Internal(err.to_string()))?
        {
            continue;
        }
        matched_requested = true;
        let local_today = local_time::local_today(db, &office.id)
            .map(date_text)
            .map_err(|err| ToolCallError::Internal(format!("office local date: {err:?}")))?;
        let operatories: Vec<Value> = organization::list_office_operatories(db, &office.id)
            .map_err(|err| ToolCallError::Internal(format!("operatories: {err:?}")))?
            .into_iter()
            .map(|op| {
                json!({
                    "id": op.id,
                    "name": op.name,
                    "kind": op.kind.as_str(),
                })
            })
            .collect();
        let providers: Vec<Value> = organization::list_office_providers(db, &office.id)
            .map_err(|err| ToolCallError::Internal(format!("providers: {err:?}")))?
            .into_iter()
            .map(|prov| {
                json!({
                    "id": prov.id,
                    "name": prov.name,
                    "role": prov.role.map(|r| r.as_str()),
                })
            })
            .collect();
        let can_schedule =
            caller_holds_all(db, client, &[Permission::ScheduleView], Some(&office.id))
                .map_err(|err| ToolCallError::Internal(err.to_string()))?;
        let appointment_types = if can_schedule {
            let types =
                schedule::appointment_types(db, &reader, &office.id).map_err(map_command_error)?;
            Value::Array(
                types
                    .into_iter()
                    .map(|t| {
                        json!({
                            "id": t.id,
                            "name": t.name,
                            "provider_role": t.provider_role,
                            "default_minutes": t.default_minutes,
                            "exam_minutes": t.exam_minutes,
                            "is_emergency": t.is_emergency,
                            "operatory_ids": t.operatory_ids,
                        })
                    })
                    .collect(),
            )
        } else {
            Value::Null
        };
        offices_json.push(json!({
            "id": office.id,
            "name": office.name,
            "timezone": office.timezone,
            "local_today": local_today,
            "providers": providers,
            "operatories": operatories,
            "appointment_types": appointment_types,
        }));
    }

    if !matched_requested {
        return Err(ToolCallError::DomainRefusal {
            code: "unknown_office",
            message: "Office not found.".to_string(),
        });
    }

    let goals = practice_preferences::analytics_goals(db, &reader).map_err(map_command_error)?;
    let mut catalogs = serde_json::Map::new();
    let mut withheld_catalogs = Vec::new();
    let requested_set: BTreeSet<&str> = include_catalogs.iter().map(String::as_str).collect();
    for cat in requested_set {
        match cat {
            "labs" => {
                if caller_holds_any(
                    db,
                    client,
                    &[Permission::SetupCatalog, Permission::ChartRecord],
                    None,
                )
                .map_err(|err| ToolCallError::Internal(err.to_string()))?
                {
                    let rows = labs::lab_directory(db, &reader).map_err(map_command_error)?;
                    catalogs.insert(
                        "labs".to_string(),
                        json!(
                            rows.into_iter()
                                .map(|lab| json!({
                                    "id": lab.id,
                                    "name": lab.name,
                                    "phone": lab.phone,
                                    "turnaround_business_days": lab.turnaround_business_days,
                                }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else {
                    withheld_catalogs.push("labs");
                }
            }
            "insurance_plans" => {
                if caller_holds_all(db, client, &[Permission::PatientView], None)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?
                {
                    let rows =
                        registration::insurance_plans(db, &reader).map_err(map_command_error)?;
                    catalogs.insert(
                        "insurance_plans".to_string(),
                        json!(
                            rows.into_iter()
                                .take(200)
                                .map(|p| json!({
                                    "insurance_plan_id": p.insurance_plan_id,
                                    "name": p.name,
                                    "carrier_id": p.carrier_id,
                                    "carrier_name": p.carrier_name,
                                    "is_medicaid": p.is_medicaid,
                                }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else {
                    withheld_catalogs.push("insurance_plans");
                }
            }
            "fee_schedules" => {
                if caller_holds_all(db, client, &[Permission::SetupCatalog], None)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?
                {
                    let rows =
                        fee_catalog::list_fee_schedules(db, &reader).map_err(map_command_error)?;
                    catalogs.insert(
                        "fee_schedules".to_string(),
                        json!(
                            rows.into_iter()
                                .map(|fs| json!({ "id": fs.id, "name": fs.name }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else {
                    withheld_catalogs.push("fee_schedules");
                }
            }
            "procedure_codes" => {
                let can_report =
                    caller_holds_all(db, client, &[Permission::ReportProduction], None)
                        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
                let can_catalog = caller_holds_all(db, client, &[Permission::SetupCatalog], None)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
                if can_report {
                    let rows = procedure_codes::list_report_procedure_codes(db, &reader)
                        .map_err(map_command_error)?;
                    catalogs.insert(
                        "procedure_codes".to_string(),
                        json!(
                            rows.into_iter()
                                .take(250)
                                .map(|c| json!({ "id": c.id, "code": c.code, "label": c.label }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else if can_catalog {
                    let rows = procedure_codes::list_procedure_codes(db, &reader)
                        .map_err(map_command_error)?;
                    catalogs.insert(
                        "procedure_codes".to_string(),
                        json!(
                            rows.into_iter()
                                .take(250)
                                .map(|c| json!({ "id": c.id, "code": c.code, "label": c.label }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else {
                    withheld_catalogs.push("procedure_codes");
                }
            }
            "referral_sources" => {
                if caller_holds_all(db, client, &[Permission::PatientView], None)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?
                {
                    let rows = referral_sources::list_referral_sources(db, &reader)
                        .map_err(map_command_error)?;
                    catalogs.insert(
                        "referral_sources".to_string(),
                        json!(
                            rows.into_iter()
                                .map(|s| json!({
                                    "id": s.id,
                                    "name": s.name,
                                    "retired": s.retired,
                                }))
                                .collect::<Vec<_>>()
                        ),
                    );
                } else {
                    withheld_catalogs.push("referral_sources");
                }
            }
            other => {
                return Err(ToolCallError::InvalidParams(format!(
                    "Unknown catalog '{other}'."
                )));
            }
        }
    }

    Ok(json!({
        "practice": {
            "id": summary.id,
            "name": summary.name,
            "timezone": summary.timezone,
            "practice_today": date_text(summary.practice_today),
        },
        "office_scope_restricted_to": client.office_id,
        "offices": offices_json,
        "analytics_goals": {
            "monthly_production_goal_cents": goals.monthly_production_goal_cents,
            "collection_rate_target_pct": goals.collection_rate_target_pct,
            "case_acceptance_target_pct": goals.case_acceptance_target_pct,
            "hygiene_reappointment_target_pct": goals.hygiene_reappointment_target_pct,
            "schedule_utilization_target_pct": goals.schedule_utilization_target_pct,
            "no_show_rate_max_pct": goals.no_show_rate_max_pct,
        },
        "catalogs": catalogs,
        "withheld_catalogs": withheld_catalogs,
    }))
}

fn run_get_practice_overview(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetPracticeOverviewArgs = parse_args("get_practice_overview", args_value)?;
    build_practice_overview(
        db,
        client,
        args.office_id.as_deref(),
        &args.include_catalogs,
    )
}

pub(crate) fn build_reports_catalog(
    db: &Db,
    client: &AuthenticatedApiClient,
    group_filter: Option<&str>,
) -> Result<Value, ToolCallError> {
    require_gate_any(db, client, REPORT_ANY_PERMS, None)?;
    if let Some(group) = group_filter
        && !matches!(
            group,
            "production"
                | "money"
                | "insurance"
                | "schedule"
                | "clinical"
                | "worklist"
                | "security"
        )
    {
        return Err(ToolCallError::InvalidParams(format!(
            "Unknown report group '{group}'."
        )));
    }
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let mut defs =
        catalog::index(db, &reader).map_err(|err| ToolCallError::Internal(err.to_string()))?;
    for &def in DAY_END_REPORTS {
        if caller_holds_all(db, client, &[def.permission], None)
            .map_err(|err| ToolCallError::Internal(err.to_string()))?
        {
            defs.push(def);
        }
    }
    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    let mut reports = Vec::new();
    for def in defs {
        if let Some(group) = group_filter
            && def.group.name() != group
        {
            continue;
        }
        if !caller_holds_all(db, client, &[def.permission], None)
            .map_err(|err| ToolCallError::Internal(err.to_string()))?
        {
            continue;
        }
        reports.push(json!({
            "name": def.name,
            "title": def.title,
            "group": def.group.name(),
            "permission": def.permission.as_str(),
            "default_period": def.default_period.name(),
            "filters": def.filters.iter().map(|f| f.name()).collect::<Vec<_>>(),
            "required_filters": def.required_filters.iter().map(|f| f.name()).collect::<Vec<_>>(),
            "group_by": def.group_by.iter().map(|g| json!({ "value": g.value, "label": g.label })).collect::<Vec<_>>(),
            "contains_phi": report_may_contain_phi(def),
        }));
    }
    Ok(json!({
        "phi_mode": if can_view_patient { "permitted" } else { "redacted_no_phi" },
        "reports": reports,
    }))
}

fn run_list_practice_reports(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ListPracticeReportsArgs = parse_args("list_practice_reports", args_value)?;
    build_reports_catalog(db, client, clean_opt(args.group.as_deref()))
}

struct PreparedReportCall {
    report_name: String,
    request: ReportRequest,
    limit: usize,
    can_view_patient: bool,
}

fn prepare_report_call(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<PreparedReportCall, ToolCallError> {
    let args: RunPracticeReportArgs = parse_args("run_practice_report", args_value)?;
    let target_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    require_gate_any(db, client, REPORT_ANY_PERMS, target_office)?;

    let Some(def) = find_report_def(args.report.trim()) else {
        return Err(ToolCallError::InvalidParams(format!(
            "Unknown report '{}'. Call list_practice_reports to see available reports.",
            args.report
        )));
    };
    require_gate(db, client, &[def.permission], target_office, false)?;

    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    if !can_view_patient {
        if clean_opt(args.patient_id.as_deref()).is_some() {
            return Err(ToolCallError::Forbidden(
                "Filtering reports by patient_id requires the 'patient.view' permission."
                    .to_string(),
            ));
        }
        if clean_opt(args.drill.as_deref()).is_some() {
            return Err(ToolCallError::Forbidden(
                "Report drill-down requires the 'patient.view' permission.".to_string(),
            ));
        }
    }

    let period = match clean_opt(args.period.as_deref()) {
        None => None,
        Some(raw) => Some(
            PeriodName::parse(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid period '{raw}'.")))?,
        ),
    };
    let from =
        match clean_opt(args.from.as_deref()) {
            None => None,
            Some(raw) => Some(parse_date(raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid from date '{raw}'."))
            })?),
        };
    let to = match clean_opt(args.to.as_deref()) {
        None => None,
        Some(raw) => Some(
            parse_date(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid to date '{raw}'.")))?,
        ),
    };
    let request = ReportRequest {
        period,
        from,
        to,
        office_id: target_office.map(ToString::to_string),
        provider_id: clean_opt(args.provider_id.as_deref()).map(ToString::to_string),
        carrier_id: clean_opt(args.carrier_id.as_deref()).map(ToString::to_string),
        appointment_type_id: clean_opt(args.appointment_type_id.as_deref())
            .map(ToString::to_string),
        weekday: clean_opt(args.weekday.as_deref()).map(ToString::to_string),
        patient_id: clean_opt(args.patient_id.as_deref()).map(ToString::to_string),
        user_id: clean_opt(args.user_id.as_deref()).map(ToString::to_string),
        procedure_code_id: clean_opt(args.procedure_code_id.as_deref()).map(ToString::to_string),
        min_days: args.min_days,
        group_by: clean_opt(args.group_by.as_deref()).map(ToString::to_string),
        drill: clean_opt(args.drill.as_deref()).map(ToString::to_string),
    };
    let limit = args.limit.unwrap_or(100).clamp(1, 250);
    Ok(PreparedReportCall {
        report_name: def.name.to_string(),
        request,
        limit,
        can_view_patient,
    })
}

fn serialize_cell(cell: &Cell, col: &Column, mode: PhiDisclosureMode) -> Value {
    match cell {
        Cell::Empty => Value::Null,
        Cell::Number(num) => json!(num),
        Cell::Text(text) => {
            if !col.phi || mode == PhiDisclosureMode::Full {
                return Value::String(text.clone());
            }
            let key_lower = col.key.to_ascii_lowercase();
            let label_lower = col.label.to_ascii_lowercase();
            if key_lower.contains("birth")
                || key_lower.contains("dob")
                || label_lower.contains("birth")
            {
                Value::String(mask_birth_date(text, mode))
            } else if key_lower.contains("chart") && key_lower.contains("number") {
                Value::String(mask_chart_number(text, mode))
            } else if key_lower.contains("phone")
                || key_lower.contains("email")
                || key_lower.contains("contact")
                || key_lower.contains("address")
                || label_lower.contains("phone")
                || label_lower.contains("email")
                || label_lower.contains("contact")
                || label_lower.contains("address")
            {
                Value::String("[redacted]".to_string())
            } else {
                Value::String(format_name_for_mode(text, mode))
            }
        }
    }
}

fn serialize_total_cell(cell: &Cell) -> Value {
    match cell {
        Cell::Empty => Value::Null,
        Cell::Text(text) => Value::String(text.clone()),
        Cell::Number(num) => json!(num),
    }
}

fn column_kind_str(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Text => "text",
        ColumnKind::Date => "date",
        ColumnKind::Money => "money_cents",
        ColumnKind::Count => "count",
        ColumnKind::Percent => "percent_bp",
    }
}

fn format_report_json(
    report: Report,
    limit: usize,
    can_view_patient: bool,
    mode: PhiDisclosureMode,
) -> Value {
    let mut kept_indices = Vec::new();
    let mut columns_json = Vec::new();
    let mut stripped_phi_col = false;
    let mut has_phi_col = false;
    for (idx, col) in report.columns.iter().enumerate() {
        if col.phi {
            has_phi_col = true;
        }
        if !can_view_patient && col.phi {
            stripped_phi_col = true;
            continue;
        }
        kept_indices.push(idx);
        columns_json.push(json!({
            "key": col.key,
            "label": col.label,
            "kind": column_kind_str(col.kind),
            "basis": col.basis,
        }));
    }

    let total_rows = report.rows.len();
    let truncated = total_rows > limit;
    let mut redacted_patient_ids = false;
    let mut any_patient_row = false;
    let rows_json: Vec<Value> = report
        .rows
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(row_idx, row)| {
            let cells: Vec<Value> = kept_indices
                .iter()
                .map(|&idx| {
                    row.cells
                        .get(idx)
                        .map(|c| serialize_cell(c, &report.columns[idx], mode))
                        .unwrap_or(Value::Null)
                })
                .collect();
            let has_patient_id = row.patient_id.is_some();
            if has_patient_id {
                any_patient_row = true;
            }
            if !can_view_patient && has_patient_id {
                redacted_patient_ids = true;
            }
            let key = if !can_view_patient && (has_patient_id || stripped_phi_col) {
                format!("row-{}", row_idx + 1)
            } else {
                row.key
            };
            let mut obj = json!({
                "key": key,
                "cells": cells,
            });
            if can_view_patient {
                if let Some(pid) = row.patient_id {
                    obj["patient_id"] = Value::String(pid);
                }
                if let Some(drill) = row.drill {
                    obj["drill"] = Value::String(drill);
                }
            }
            obj
        })
        .collect();

    let totals = report.totals.map(|totals_row| {
        kept_indices
            .iter()
            .map(|&idx| {
                totals_row
                    .get(idx)
                    .map(serialize_total_cell)
                    .unwrap_or(Value::Null)
            })
            .collect::<Vec<_>>()
    });

    let definitions: Vec<Value> = report
        .definitions
        .into_iter()
        .map(|d| json!({ "term": d.term, "text": d.text }))
        .collect();

    let filters: Vec<Value> = report
        .filters
        .into_iter()
        .map(|f| json!({ "name": f.name, "value": f.value, "label": f.label }))
        .collect();

    let phi_redacted = !can_view_patient && (stripped_phi_col || redacted_patient_ids);

    let mut result = json!({
        "report": report.name,
        "title": report.title,
        "period": report.period.map(|p| json!({
            "from": date_text(p.from),
            "to": date_text(p.to),
            "label": p.label,
        })),
        "office_id": report.office_id,
        "filters": filters,
        "columns": columns_json,
        "rows": rows_json,
        "row_count": total_rows,
        "truncated": truncated,
        "totals": totals,
        "definitions": definitions,
        "phi_redacted": phi_redacted,
    });
    if can_view_patient && let Some(td) = report.totals_drill {
        result["totals_drill"] = Value::String(td);
    }
    if has_phi_col || any_patient_row {
        finalize_phi_payload(&mut result, mode);
    }
    result
}

fn run_practice_report_sync(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let prepared = prepare_report_call(db, client, args_value)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let pending = db
        .in_transaction(|db| {
            catalog::read_for_audit(db, &reader, &prepared.report_name, &prepared.request)
        })
        .map_err(map_report_error)?;
    let report = pending.finish(db).map_err(map_report_error)?;
    Ok(format_report_json(
        report,
        prepared.limit,
        prepared.can_view_patient,
        mode,
    ))
}

async fn run_practice_report_async(
    store: &Store,
    client: AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let client_for_gate = client.clone();
    let prepared = store
        .read_auth(true, move |db| {
            prepare_report_call(db, &client_for_gate, args_value)
        })
        .await
        .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))??;

    let report_name = prepared.report_name.clone();
    let request = prepared.request.clone();
    let acting_user = client.acting_user_id.clone();

    let pending = store
        .report(move |db| {
            let reader = Reader {
                user_id: &acting_user,
            };
            db.in_transaction(|db| catalog::read_for_audit(db, &reader, &report_name, &request))
        })
        .await
        .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))?
        .map_err(map_report_error)?;

    let report = store
        .report_write(move |db| pending.finish(db))
        .await
        .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))?
        .map_err(map_report_error)?;

    Ok(format_report_json(
        report,
        prepared.limit,
        prepared.can_view_patient,
        mode,
    ))
}

fn run_list_clinical_findings(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ListClinicalFindingsArgs = parse_args("list_clinical_findings", args_value)?;
    let target_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    require_gate(db, client, &[Permission::ChartView], target_office, false)?;

    let date_arg = clean_opt(args.date.as_deref());
    let from_arg = clean_opt(args.from.as_deref());
    let to_arg = clean_opt(args.to.as_deref());
    if date_arg.is_some() && (from_arg.is_some() || to_arg.is_some()) {
        return Err(ToolCallError::InvalidParams(
            "Provide either 'date' or 'from'/'to', not both.".to_string(),
        ));
    }
    let (from, to) = match (date_arg, from_arg, to_arg) {
        (Some(raw), _, _) => {
            let day = parse_date(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid date '{raw}'.")))?;
            (day, day)
        }
        (None, Some(f_raw), Some(t_raw)) => {
            let f = parse_date(f_raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid from date '{f_raw}'."))
            })?;
            let t = parse_date(t_raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid to date '{t_raw}'."))
            })?;
            if f > t {
                return Err(ToolCallError::InvalidParams(
                    "Invalid date range (from must be on or before to).".to_string(),
                ));
            }
            (f, t)
        }
        (None, Some(_), None) => {
            return Err(ToolCallError::InvalidParams(
                "Explicit date range requires both 'from' and 'to' (missing to).".to_string(),
            ));
        }
        (None, None, Some(_)) => {
            return Err(ToolCallError::InvalidParams(
                "Explicit date range requires both 'from' and 'to' (missing from).".to_string(),
            ));
        }
        (None, None, None) => {
            let today = match target_office {
                Some(oid) => local_time::local_today(db, oid).map_err(|err| match err {
                    ZoneError::UnknownOffice => ToolCallError::DomainRefusal {
                        code: "unknown_office",
                        message: format!("Unknown office '{oid}'."),
                    },
                    other => ToolCallError::Internal(format!("local_today: {other:?}")),
                })?,
                None => organization::practice_summary(db)
                    .map(|s| s.practice_today)
                    .map_err(|err| ToolCallError::Internal(format!("practice_today: {err:?}")))?,
            };
            (today, today)
        }
    };

    let finding_type = match clean_opt(args.finding_type.as_deref()) {
        None => None,
        Some(raw) => Some(FindingType::parse(raw).ok_or_else(|| {
            ToolCallError::InvalidParams(format!("Unknown finding_type '{raw}'."))
        })?),
    };

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let rows = clinical::list_clinical_findings(
        db,
        &reader,
        &ClinicalFindingsQuery {
            from,
            to,
            office_id: target_office,
            finding_type,
            conditions_only: args.conditions_only.unwrap_or(true),
            include_perio_diagnoses: args.include_perio_diagnoses.unwrap_or(true),
        },
    )
    .map_err(map_command_error)?;

    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let limit = args.limit.unwrap_or(100).clamp(1, 200);
    let total = rows.len();
    let findings_json: Vec<Value> = rows
        .into_iter()
        .take(limit)
        .map(|rec| {
            let mut item = json!({
                "id": rec.id,
                "source": rec.source,
                "office_id": rec.office_id,
                "observed_on": date_text(rec.observed_on),
                "finding_type": rec.finding_type,
                "label": rec.label,
                "status": rec.status,
                "tooth": rec.tooth,
                "surfaces": rec.surfaces,
                "region_kind": rec.region_kind,
                "region": rec.region,
            });
            if can_view_patient {
                item["patient_id"] = Value::String(rec.patient_id);
                item["chart_id"] = Value::String(rec.chart_id);
                item["patient_name"] = Value::String(format_name_for_mode(&rec.patient_name, mode));
            }
            item
        })
        .collect();

    let mut result = json!({
        "from": date_text(from),
        "to": date_text(to),
        "office_id": target_office,
        "findings": findings_json,
        "total_count": total,
        "truncated": total > limit,
        "phi_redacted": !can_view_patient,
    });
    finalize_phi_payload(&mut result, mode);
    Ok(result)
}

fn run_get_day_schedule(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetDayScheduleArgs = parse_args("get_day_schedule", args_value)?;
    let requested_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    require_gate(
        db,
        client,
        &[Permission::ScheduleView],
        requested_office,
        false,
    )?;
    let office_id = resolve_single_office(db, client, args.office_id.as_deref())?;
    require_gate(
        db,
        client,
        &[Permission::ScheduleView],
        Some(&office_id),
        false,
    )?;

    let date = match clean_opt(args.date.as_deref()) {
        Some(raw) => parse_date(raw)
            .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid date '{raw}'.")))?,
        None => local_time::local_today(db, &office_id).map_err(|err| match err {
            ZoneError::UnknownOffice => ToolCallError::DomainRefusal {
                code: "unknown_office",
                message: format!("Unknown office '{office_id}'."),
            },
            other => ToolCallError::Internal(format!("local_today: {other:?}")),
        })?,
    };

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let book = day_book::day_book(db, &reader, &office_id, date).map_err(|err| match err {
        DayBookError::Command(cmd) => map_command_error(cmd),
        DayBookError::Zone(ZoneError::UnknownOffice) => ToolCallError::DomainRefusal {
            code: "unknown_office",
            message: format!("Unknown office '{office_id}'."),
        },
        other => ToolCallError::DomainRefusal {
            code: "day_book_refused",
            message: format!("{other:?}"),
        },
    })?;

    let can_view_patient =
        caller_holds_all(db, client, &[Permission::PatientView], Some(&office_id))
            .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let can_view_chart = caller_holds_all(db, client, &[Permission::ChartView], Some(&office_id))
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let can_view_money =
        caller_holds_all(db, client, &[Permission::MoneyViewLedger], Some(&office_id))
            .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    let provider_filter = clean_opt(args.provider_id.as_deref());
    let operatory_filter = clean_opt(args.operatory_id.as_deref());
    let status_filter = clean_opt(args.status.as_deref());
    let limit = args.limit.unwrap_or(100).clamp(1, 250);

    let filtered: Vec<_> = book
        .appointments
        .into_iter()
        .filter(|appt| {
            if let Some(pid) = provider_filter
                && !appt
                    .provider_segments
                    .iter()
                    .any(|seg| seg.provider_id == pid)
            {
                return false;
            }
            if let Some(oid) = operatory_filter
                && appt.operatory_id.as_deref() != Some(oid)
            {
                return false;
            }
            if let Some(st) = status_filter
                && appt.status != st
            {
                return false;
            }
            true
        })
        .collect();
    let total_appointments = filtered.len();
    let truncated = total_appointments > limit;

    let appointments_json: Vec<Value> = filtered
        .into_iter()
        .take(limit)
        .map(|appt| {
            let mut item = json!({
                "appointment_id": appt.appointment_id,
                "operatory_id": appt.operatory_id,
                "starts_local": local_datetime_text(appt.starts_local),
                "ends_local": local_datetime_text(appt.ends_local),
                "status": appt.status,
                "confirmation": appt.confirmation,
                "asap": appt.asap,
                "appointment_type": appt.appointment_type.map(|t| json!({
                    "id": t.id,
                    "name": t.name,
                    "is_emergency": t.is_emergency,
                })),
                "providers": appt.provider_segments.into_iter().map(|s| json!({
                    "provider_id": s.provider_id,
                    "provider_name": s.provider_name,
                    "starts_local": local_datetime_text(s.starts_local),
                    "ends_local": local_datetime_text(s.ends_local),
                })).collect::<Vec<_>>(),
                "procedure_codes": appt.procedure_codes,
                "medical_alert": appt.medical_alert,
                "verify_coverage": appt.verify_coverage,
                "missing_forms_count": appt.missing_forms_count,
                "lab": appt.lab.map(|l| json!({
                    "lab_case_id": l.lab_case_id,
                    "lab_name": l.lab_name,
                    "stage": l.stage,
                    "overdue": l.overdue,
                    "due_on": l.due_on.map(date_text),
                    "is_try_in": l.is_try_in,
                })),
            });
            if can_view_patient {
                item["patient_id"] = Value::String(appt.patient_id);
                item["chart_id"] = Value::String(appt.chart_id);
                item["patient_name"] =
                    Value::String(format_name_for_mode(&appt.patient_name, mode));
                item["chart_number"] = appt
                    .chart_number
                    .map(|cn| Value::String(mask_chart_number(&cn, mode)))
                    .unwrap_or(Value::Null);
                item["birth_date"] = appt
                    .birth_date
                    .map(|d| Value::String(mask_birth_date(&date_text(d), mode)))
                    .unwrap_or(Value::Null);
                item["plan_name"] = appt.plan_name.map(Value::String).unwrap_or(Value::Null);
            }
            if can_view_chart {
                item["alerts"] = json!(appt.alerts);
            }
            if can_view_money {
                item["balance_cents"] = appt.balance_cents.map(|c| json!(c)).unwrap_or(Value::Null);
            }
            item
        })
        .collect();

    let mut result = json!({
        "office_id": book.office_id,
        "office_name": book.office_name,
        "timezone": book.timezone,
        "date": date_text(book.date),
        "open_hours": book.open_hours.map(|h| json!({
            "opens_local": local_datetime_text(h.opens_local),
            "closes_local": local_datetime_text(h.closes_local),
        })),
        "operatories": book.operatories.into_iter().map(|op| json!({
            "id": op.id,
            "name": op.name,
            "kind": op.kind.as_str(),
            "available_minutes": op.available_minutes,
            "open_minutes": op.open_minutes,
        })).collect::<Vec<_>>(),
        "utilization": {
            "available_minutes": book.utilization.available_minutes,
            "booked_minutes": book.utilization.booked_minutes,
            "open_minutes": book.utilization.open_minutes,
            "utilization_pct_bp": (book.utilization.ratio * 10_000.0).round() as i64,
        },
        "production": book.production.map(|p| json!({
            "scheduled_cents": p.scheduled_cents,
            "goal_cents": p.goal_cents,
        })),
        "cancelled_production_cents": book.cancelled_production_cents,
        "blockouts": book.blockouts.into_iter().map(|b| json!({
            "resource_name": b.resource_name,
            "starts_local": local_datetime_text(b.starts_local),
            "ends_local": local_datetime_text(b.ends_local),
        })).collect::<Vec<_>>(),
        "appointments": appointments_json,
        "appointment_count": total_appointments,
        "truncated": truncated,
        "phi_redacted": !can_view_patient,
    });
    finalize_phi_payload(&mut result, mode);
    Ok(result)
}

fn run_get_day_sheet(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetDaySheetArgs = parse_args("get_day_sheet", args_value)?;
    let requested_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    require_gate(
        db,
        client,
        &[Permission::ReportProduction, Permission::ReportFinancial],
        requested_office,
        false,
    )?;
    let office_id = resolve_single_office(db, client, args.office_id.as_deref())?;
    require_gate(
        db,
        client,
        &[Permission::ReportProduction, Permission::ReportFinancial],
        Some(&office_id),
        false,
    )?;
    let day = match clean_opt(args.date.as_deref()) {
        None => None,
        Some(raw) => Some(
            parse_date(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid date '{raw}'.")))?,
        ),
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let sheet = day_sheet::day_sheet(db, &reader, &office_id, day).map_err(map_command_error)?;
    Ok(json!({
        "office_id": sheet.office_id,
        "day": date_text(sheet.day),
        "closed": sheet.closed,
        "closed_through": sheet.closed_through.map(date_text),
        "net_production_cents": sheet.net_production_cents,
        "undeposited_cents": sheet.undeposited_cents,
        "card_undeposited_cents": sheet.card_undeposited_cents,
        "production": {
            "total_cents": sheet.production.total_cents,
            "lines": sheet.production.lines.into_iter().map(|l| json!({
                "provider_id": l.provider_id,
                "provider": l.provider,
                "count": l.count,
                "cents": l.cents,
            })).collect::<Vec<_>>(),
        },
        "adjustments": {
            "total_cents": sheet.adjustments.total_cents,
            "lines": sheet.adjustments.lines.into_iter().map(|l| json!({
                "account_role": l.account_role,
                "count": l.count,
                "cents": l.cents,
            })).collect::<Vec<_>>(),
        },
        "collections": {
            "total_cents": sheet.collections.total_cents,
            "lines": sheet.collections.lines.into_iter().map(|l| json!({
                "tender": l.tender,
                "count": l.count,
                "cents": l.cents,
            })).collect::<Vec<_>>(),
        },
        "refunds": {
            "total_cents": sheet.refunds.total_cents,
            "lines": sheet.refunds.lines.into_iter().map(|l| json!({
                "tender": l.tender,
                "count": l.count,
                "cents": l.cents,
            })).collect::<Vec<_>>(),
        },
        "deposits": {
            "total_cents": sheet.deposits.total_cents,
            "lines": sheet.deposits.lines.into_iter().map(|l| json!({
                "entry_id": l.entry_id,
                "cents": l.cents,
                "undeposited_cents": l.undeposited_cents,
                "reason": l.reason,
            })).collect::<Vec<_>>(),
        },
        "corrections": {
            "total_cents": sheet.corrections.total_cents,
            "lines": sheet.corrections.lines.into_iter().map(|l| json!({
                "entry_id": l.entry_id,
                "reverses_id": l.reverses_id,
                "kind": format!("{:?}", l.kind),
                "cents": l.cents,
            })).collect::<Vec<_>>(),
        },
    }))
}

fn run_search_patients(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: SearchPatientsArgs = parse_args("search_patients", args_value)?;
    require_gate(db, client, &[Permission::PatientView], None, false)?;

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let limit = args.limit.unwrap_or(10).clamp(1, 50);
    let can_view_schedule = caller_holds_all(db, client, &[Permission::ScheduleView], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    if let Some(text) = clean_opt(args.query.as_deref()) {
        let hits = patients::search_matching_people(db, &reader, &PeopleTextQuery { text, limit })
            .map_err(map_command_error)?;
        let mut results = Vec::new();
        for hit in hits {
            if let Some(bound_office) = client.office_id.as_deref() {
                let allowed_office = patients::patient_by_id(db, &reader, &hit.patient_id)
                    .map_err(map_command_error)?
                    .is_some_and(|p| p.home_office_id == bound_office);
                if !allowed_office {
                    continue;
                }
            }
            let next_visit = if can_view_schedule {
                hit.next_visit.map(|nv| {
                    json!({
                        "appointment_id": nv.appointment_id,
                        "office_id": nv.office_id,
                        "date": date_text(nv.date),
                        "starts_local": local_datetime_text(nv.starts_local),
                    })
                })
            } else {
                None
            };
            results.push(json!({
                "person_id": hit.person_id,
                "patient_id": hit.patient_id,
                "chart_id": hit.chart_id,
                "display_name": format_name_for_mode(&hit.display_name, mode),
                "chart_number": hit.chart_number.map(|cn| mask_chart_number(&cn, mode)),
                "birth_date": hit.birth_date.map(|d| mask_birth_date(&date_text(d), mode)),
                "next_visit": next_visit,
                "next_visit_withheld": !can_view_schedule || hit.next_visit_withheld,
            }));
        }
        let mut payload = json!({ "patients": results });
        finalize_phi_payload(&mut payload, mode);
        return Ok(payload);
    }

    let first_name = clean_opt(args.first_name.as_deref()).unwrap_or("");
    let last_name = clean_opt(args.last_name.as_deref()).unwrap_or("");
    if first_name.is_empty() && last_name.is_empty() {
        return Err(ToolCallError::InvalidParams(
            "Provide either 'query' or 'first_name'/'last_name'.".to_string(),
        ));
    }
    let birth_date =
        match clean_opt(args.birth_date.as_deref()) {
            None => None,
            Some(raw) => Some(parse_date(raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid birth_date '{raw}'."))
            })?),
        };
    let matches = patients::search_people(
        db,
        &reader,
        &PersonQuery {
            first_name,
            last_name,
            birth_date,
        },
    )
    .map_err(map_command_error)?;
    let mut results = Vec::new();
    for m in matches.into_iter().take(limit as usize) {
        let Some(patient_id) = m.patient_id else {
            continue;
        };
        let view = patients::patient_by_id(db, &reader, &patient_id).map_err(map_command_error)?;
        let Some(view) = view else {
            continue;
        };
        if let Some(bound_office) = client.office_id.as_deref()
            && view.home_office_id != bound_office
        {
            continue;
        }
        results.push(json!({
            "person_id": m.person_id,
            "patient_id": view.patient_id,
            "chart_id": view.chart_id,
            "display_name": format_name_for_mode(&view.display_name, mode),
            "chart_number": view.chart_number.map(|cn| mask_chart_number(&cn, mode)),
            "birth_date": view.birth_date.map(|d| mask_birth_date(&d, mode)),
            "home_office_id": view.home_office_id,
        }));
    }
    let mut payload = json!({ "patients": results });
    finalize_phi_payload(&mut payload, mode);
    Ok(payload)
}

fn verify_patient_office_scope(
    db: &Db,
    client: &AuthenticatedApiClient,
    reader: &Reader,
    patient_id: &str,
) -> Result<Option<patients::PatientView>, ToolCallError> {
    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if client.office_id.is_some() && !can_view_patient {
        return Err(ToolCallError::Forbidden(
            "Office-scoped patient lookups require the 'patient.view' permission.".to_string(),
        ));
    }
    if !can_view_patient {
        return Ok(None);
    }
    let Some(patient) =
        patients::patient_by_id(db, reader, patient_id).map_err(map_command_error)?
    else {
        return Err(ToolCallError::DomainRefusal {
            code: "unknown_patient",
            message: "Patient not found.".to_string(),
        });
    };
    if let Some(bound_office) = client.office_id.as_deref()
        && patient.home_office_id != bound_office
    {
        return Err(ToolCallError::Forbidden(
            "Patient belongs to an office outside the caller's scope.".to_string(),
        ));
    }
    Ok(Some(patient))
}

fn run_get_patient_ledger(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetPatientLedgerArgs = parse_args("get_patient_ledger", args_value)?;
    require_gate(db, client, &[Permission::MoneyViewLedger], None, false)?;

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let patient_opt = verify_patient_office_scope(db, client, &reader, &args.patient_id)?;
    let can_export = caller_holds_all(db, client, &[Permission::PhiExport], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let reveal_identifiers = can_export && mode == PhiDisclosureMode::Full;

    let ledger =
        receipts::patient_ledger(db, &reader, &args.patient_id).map_err(map_command_error)?;
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let total_rows = ledger.rows.len();
    let truncated = total_rows > limit;

    let rows_json: Vec<Value> = ledger
        .rows
        .into_iter()
        .rev()
        .take(limit)
        .map(|row| {
            json!({
                "kind": row.kind.as_str(),
                "occurred_on": date_text(row.occurred_on),
                "code": row.code,
                "tooth": row.tooth,
                "surfaces": row.surfaces,
                "provider": row.provider,
                "tender": row.tender,
                "payer": row.payer,
                "amount_cents": row.amount_cents,
                "entry_total_cents": row.entry_total_cents,
                "entry_state": format!("{:?}", row.entry_state),
                "reason": row.reason,
                "procedure_id": row.procedure_id,
                "receipt_id": row.receipt_id,
            })
        })
        .collect();

    let payment_plan = ledger.payment_plan.map(|plan| {
        json!({
            "id": plan.id,
            "total_cents": plan.total_cents,
            "paid_cents": plan.paid_cents,
            "balance_cents": plan.balance_cents,
            "started_on": date_text(plan.started_on),
            "installments": plan.installments.into_iter().map(|inst| json!({
                "position": inst.position,
                "due_on": date_text(inst.due_on),
                "amount_cents": inst.amount_cents,
                "paid_cents": inst.paid_cents,
                "standing": format!("{:?}", inst.standing),
            })).collect::<Vec<_>>(),
        })
    });

    let responsible_id = if reveal_identifiers {
        ledger.responsible_person_id
    } else {
        mask_identifier(&ledger.responsible_person_id)
    };

    let mut payload = json!({
        "patient_id": args.patient_id,
        "display_name": patient_opt.as_ref().map(|p| format_name_for_mode(&p.display_name, mode)),
        "responsible_person_id": responsible_id,
        "identifiers_masked": !reveal_identifiers,
        "summary": {
            "balance_cents": ledger.balance_cents,
            "patient_due_cents": ledger.patient_due_cents,
            "insurance_pending_cents": ledger.insurance_pending_cents,
            "write_off_pending_cents": ledger.write_off_pending_cents,
            "insurance_estimate_cents": ledger.insurance_estimate_cents,
            "write_off_estimate_cents": ledger.write_off_estimate_cents,
            "insurance_estimate_basis": ledger.insurance_estimate_basis.as_ref().map(|b| json!({
                "kind": b.kind(),
                "note": b.note(),
            })),
            "credit_cents": ledger.credit_cents,
            "applicable_credit_cents": ledger.applicable_credit_cents,
        },
        "pending_claims": ledger.pending_claims.into_iter().map(|c| json!({
            "claim_id": c.claim_id,
            "submitted_at": c.submitted_at,
        })).collect::<Vec<_>>(),
        "uncharged_procedures": ledger.uncharged.into_iter().map(|u| json!({
            "procedure_id": u.procedure_id,
            "code": u.code,
            "tooth": u.tooth,
            "surfaces": u.surfaces,
            "provider": u.provider,
            "fee_cents": u.fee_cents,
        })).collect::<Vec<_>>(),
        "payment_plan": payment_plan,
        "recent_rows": rows_json,
        "total_row_count": total_rows,
        "truncated": truncated,
    });
    finalize_phi_payload(&mut payload, mode);
    Ok(payload)
}

fn serialize_history_records(records: Vec<HistoryRecord>) -> Vec<Value> {
    records
        .into_iter()
        .map(|rec| {
            json!({
                "id": rec.listed.entry.id,
                "name": rec.listed.entry.name,
                "detail": rec.listed.entry.detail,
                "status": rec.listed.entry.status,
                "recorded_on": date_text(rec.listed.recorded_on),
                "recorded_by": rec.listed.recorded_by,
            })
        })
        .collect()
}

fn run_get_patient_clinical_record(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetPatientClinicalRecordArgs = parse_args("get_patient_clinical_record", args_value)?;
    require_gate_any(db, client, CLINICAL_ANY_PERMS, None)?;

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let patient_id_arg = clean_opt(args.patient_id.as_deref());
    let chart_id_arg = clean_opt(args.chart_id.as_deref());
    if patient_id_arg.is_none() && chart_id_arg.is_none() {
        return Err(ToolCallError::InvalidParams(
            "Provide either 'patient_id' or 'chart_id'.".to_string(),
        ));
    }

    let (resolved_patient_id, resolved_chart_id, home_office_id) = if let Some(pid) = patient_id_arg
    {
        require_gate(db, client, &[Permission::PatientView], None, false)?;
        let Some(patient) = patients::patient_by_id(db, &reader, pid).map_err(map_command_error)?
        else {
            return Err(ToolCallError::DomainRefusal {
                code: "unknown_patient",
                message: "Patient not found.".to_string(),
            });
        };
        if let Some(bound_office) = client.office_id.as_deref()
            && patient.home_office_id != bound_office
        {
            return Err(ToolCallError::Forbidden(
                "Patient belongs to an office outside the caller's scope.".to_string(),
            ));
        }
        let Some(patient_chart_id) = patient.chart_id else {
            return Err(ToolCallError::DomainRefusal {
                code: "unknown_chart",
                message: "Patient has no active office chart.".to_string(),
            });
        };
        if let Some(requested_cid) = chart_id_arg
            && requested_cid != patient_chart_id
        {
            return Err(ToolCallError::DomainRefusal {
                code: "unknown_chart",
                message: "Chart does not belong to the specified patient.".to_string(),
            });
        }
        (
            Some(patient.patient_id),
            patient_chart_id,
            Some(patient.home_office_id),
        )
    } else {
        let cid = chart_id_arg.expect("checked above").to_string();
        if client.office_id.is_some() {
            let can_chart = caller_holds_all(db, client, &[Permission::ChartView], None)
                .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            let can_patient = caller_holds_all(db, client, &[Permission::PatientView], None)
                .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            if !can_chart || !can_patient {
                return Err(ToolCallError::Forbidden(
                    "Office-scoped chart lookups require 'patient.view' (pass patient_id)."
                        .to_string(),
                ));
            }
            let est = estimates::patient_estimate(db, &reader, &cid).map_err(map_command_error)?;
            let patient = verify_patient_office_scope(db, client, &reader, &est.patient_id)?;
            (Some(est.patient_id), cid, patient.map(|p| p.home_office_id))
        } else {
            (None, cid, None)
        }
    };

    let office_ref = home_office_id.as_deref();
    let can_view_chart = caller_holds_all(db, client, &[Permission::ChartView], office_ref)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let can_view_notes = caller_holds_all(db, client, &[Permission::NoteView], office_ref)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    let requested_sections: Vec<&str> = if args.sections.is_empty() {
        vec![
            "medical_history",
            "perio",
            "procedures",
            "prescriptions",
            "referrals",
            "notes",
        ]
    } else {
        args.sections.iter().map(String::as_str).collect()
    };

    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let mut data = serde_json::Map::new();
    let mut withheld_sections = Vec::new();

    for section in requested_sections {
        match section {
            "medical_history" => {
                if !can_view_chart {
                    withheld_sections.push("medical_history");
                    continue;
                }
                let mh = history::medical_history(db, &reader, &resolved_chart_id)
                    .map_err(map_command_error)?;
                let allergy_status = match mh.allergy_status {
                    AllergyStatus::UnknownHistory => json!({ "status": "unknown_history" }),
                    AllergyStatus::NoKnownAllergies { recorded_at, .. } => {
                        json!({ "status": "no_known_allergies", "recorded_at": recorded_at })
                    }
                    AllergyStatus::HasAllergies { active } => {
                        json!({ "status": "has_allergies", "active_count": active })
                    }
                };
                data.insert(
                    "medical_history".to_string(),
                    json!({
                        "allergy_status": allergy_status,
                        "last_review": mh.last_review.map(|r| json!({
                            "user_name": r.user_name,
                            "recorded_at": r.recorded_at,
                            "lists": r.lists,
                            "patient_confirmed": r.patient_confirmed,
                        })),
                        "allergies": serialize_history_records(mh.allergies),
                        "medications": serialize_history_records(mh.medications),
                        "risk_flags": serialize_history_records(mh.risk_flags),
                        "vitals": serialize_history_records(mh.vitals),
                        "premed_taken_today": mh.premed_taken_today.map(|p| json!({
                            "user_name": p.user_name,
                            "recorded_at": p.recorded_at,
                        })),
                    }),
                );
            }
            "perio" => {
                if !can_view_chart {
                    withheld_sections.push("perio");
                    continue;
                }
                let today = match office_ref {
                    Some(oid) => local_time::local_today(db, oid)
                        .map_err(|err| ToolCallError::Internal(format!("local_today: {err:?}")))?,
                    None => organization::practice_summary(db)
                        .map(|s| s.practice_today)
                        .map_err(|err| {
                            ToolCallError::Internal(format!("practice_today: {err:?}"))
                        })?,
                };
                let exams = perio::list_perio_exams(db, &reader, &resolved_chart_id, today)
                    .map_err(map_command_error)?;
                data.insert(
                    "perio".to_string(),
                    json!(
                        exams
                            .into_iter()
                            .take(limit)
                            .map(|ex| json!({
                                "id": ex.id,
                                "exam_on": ex.exam_on,
                                "status": ex.status,
                                "site_count": ex.site_count,
                                "sites_assessed": ex.sites_assessed,
                                "sites_eligible": ex.sites_eligible,
                                "coverage": format!("{:?}", ex.coverage),
                            }))
                            .collect::<Vec<_>>()
                    ),
                );
            }
            "procedures" => {
                if !can_view_chart {
                    withheld_sections.push("procedures");
                    continue;
                }
                let entries = chart_state::chart_entries(db, &reader, &resolved_chart_id)
                    .map_err(map_command_error)?;
                let total = entries.len();
                data.insert(
                    "procedures".to_string(),
                    json!({
                        "total_count": total,
                        "truncated": total > limit,
                        "entries": entries
                            .into_iter()
                            .rev()
                            .take(limit)
                            .map(|e| json!({
                                "id": e.id,
                                "stream": match e.stream {
                                    ChartEntryStream::Procedure => "procedure",
                                    ChartEntryStream::Finding => "finding",
                                },
                                "date": date_text(e.date),
                                "kind": e.kind,
                                "label": e.label,
                                "status": e.status,
                                "tooth": e.tooth,
                                "surfaces": e.surfaces,
                                "region": e.region,
                                "provider": e.provider,
                            }))
                            .collect::<Vec<_>>(),
                    }),
                );
            }
            "prescriptions" => {
                if !can_view_chart {
                    withheld_sections.push("prescriptions");
                    continue;
                }
                let rxs = prescriptions::list_prescriptions(db, &reader, &resolved_chart_id)
                    .map_err(map_command_error)?;
                data.insert(
                    "prescriptions".to_string(),
                    json!(
                        rxs.into_iter()
                            .take(limit)
                            .map(|rx| json!({
                                "id": rx.id,
                                "written_on": date_text(rx.written_on),
                                "drug_name": rx.drug_name,
                                "strength": rx.strength,
                                "directions": rx.directions,
                                "quantity": rx.quantity,
                                "refills": rx.refills,
                                "status": rx.status,
                                "prescriber_name": rx.prescriber_name,
                            }))
                            .collect::<Vec<_>>()
                    ),
                );
            }
            "referrals" => {
                if !can_view_chart {
                    withheld_sections.push("referrals");
                    continue;
                }
                let refs = referrals::list_outgoing_referrals(db, &reader, &resolved_chart_id)
                    .map_err(map_command_error)?;
                data.insert(
                    "referrals".to_string(),
                    json!(
                        refs.into_iter()
                            .take(limit)
                            .map(|r| json!({
                                "id": r.id,
                                "recipient_name": r.recipient_name,
                                "recipient_specialty": r.recipient_specialty,
                                "recipient_practice_name": r.recipient_practice_name,
                                "referring_provider_name": r.referring_provider_name,
                                "tooth": r.tooth,
                                "reason": r.reason,
                                "status": r.status.as_str(),
                                "sent_on": date_text(r.sent_on),
                                "scheduled_on": r.scheduled_on.map(date_text),
                                "completed_on": r.completed_on.map(date_text),
                            }))
                            .collect::<Vec<_>>()
                    ),
                );
            }
            "notes" => {
                if !can_view_notes {
                    withheld_sections.push("notes");
                    continue;
                }
                let note_rows = notes::chart_notes(db, &reader, &resolved_chart_id)
                    .map_err(map_command_error)?;
                let total = note_rows.len();
                if mode != PhiDisclosureMode::Full {
                    data.insert(
                        "notes".to_string(),
                        json!({
                            "total_count": total,
                            "notes_withheld_by_phi_mode": true,
                            "message": "Free-text clinical note bodies are withheld in HIPAA-sanitized session mode. Ask the doctor to confirm elevating session PHI mode to 'full' via set_session_phi_mode to read clinical notes.",
                        }),
                    );
                } else {
                    data.insert(
                        "notes".to_string(),
                        json!({
                            "total_count": total,
                            "truncated": total > limit,
                            "notes_withheld_by_phi_mode": false,
                            "items": note_rows
                                .into_iter()
                                .rev()
                                .take(limit)
                                .map(|n| json!({
                                    "id": n.id,
                                    "recorded_at": n.recorded_at,
                                    "author_name": n.author_name,
                                    "provider_name": n.provider_name,
                                    "appointment_id": n.appointment_id,
                                    "teeth": n.teeth,
                                    "signed": n.signed.map(|s| json!({
                                        "signer_name": s.signer_name,
                                        "signed_at": s.signed_at,
                                    })),
                                    "body": n.body,
                                }))
                                .collect::<Vec<_>>(),
                        }),
                    );
                }
            }
            other => {
                return Err(ToolCallError::InvalidParams(format!(
                    "Unknown clinical section '{other}'."
                )));
            }
        }
    }

    let mut payload = json!({
        "patient_id": resolved_patient_id,
        "chart_id": resolved_chart_id,
        "sections": data,
        "withheld_sections": withheld_sections,
    });
    finalize_phi_payload(&mut payload, mode);
    Ok(payload)
}

fn run_list_staff_tasks(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ListStaffTasksArgs = parse_args("list_staff_tasks", args_value)?;
    let target_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    let patient_filter = clean_opt(args.patient_id.as_deref());
    if patient_filter.is_some() {
        require_gate(
            db,
            client,
            &[Permission::ScheduleView, Permission::PatientView],
            target_office,
            false,
        )?;
    } else {
        require_gate(
            db,
            client,
            &[Permission::ScheduleView],
            target_office,
            false,
        )?;
    }

    let status = match clean_opt(args.status.as_deref()) {
        None => None,
        Some("open") => Some(TaskState::Open),
        Some("snoozed") => Some(TaskState::Snoozed),
        Some("completed") => Some(TaskState::Completed),
        Some("cancelled") => Some(TaskState::Cancelled),
        Some(other) => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid task status '{other}'."
            )));
        }
    };
    let due_on_or_before = match clean_opt(args.due_on_or_before.as_deref()) {
        None => None,
        Some(raw) => Some(SqlDate(parse_date(raw).ok_or_else(|| {
            ToolCallError::InvalidParams(format!("Invalid due_on_or_before date '{raw}'."))
        })?)),
    };

    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let tasks_list = tasks::list_tasks(
        db,
        &reader,
        &TaskFilter {
            mine: false,
            unassigned: args.unassigned.unwrap_or(false),
            role_id: None,
            office_id: target_office,
            patient_id: patient_filter,
            status,
            overdue_only: args.overdue_only.unwrap_or(false),
            due_on_or_before,
        },
    )
    .map_err(map_command_error)?;

    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let total = tasks_list.len();
    let items: Vec<Value> = tasks_list
        .into_iter()
        .take(limit)
        .map(|t| {
            let show_notes =
                t.patient_id.is_none() || (can_view_patient && mode == PhiDisclosureMode::Full);
            let mut item = json!({
                "task_id": t.id,
                "office_id": t.office_id,
                "title": t.title,
                "notes": if show_notes { t.notes } else { None },
                "priority": t.priority.as_str(),
                "status": t.status.as_str(),
                "overdue": t.overdue,
                "actionable": t.actionable,
                "entity_kind": t.entity_kind.as_str(),
                "due_on": t.due_on.map(|d| date_text(d.0)),
                "snoozed_until": t.snoozed_until.map(|d| date_text(d.0)),
                "assigned_user_name": t.assigned_user_name,
                "assigned_role_name": t.assigned_role_name,
                "created_at": t.created_at,
            });
            let is_patient_task = t.patient_id.is_some();
            if can_view_patient {
                item["patient_id"] = t.patient_id.map(Value::String).unwrap_or(Value::Null);
                item["patient_name"] = t
                    .patient_name
                    .map(|n| Value::String(format_name_for_mode(&n, mode)))
                    .unwrap_or(Value::Null);
                item["entity_id"] = t.entity_id.map(Value::String).unwrap_or(Value::Null);
            }
            if is_patient_task {
                sanitize_phi_value(&mut item, mode);
            }
            item
        })
        .collect();

    let mut payload = json!({
        "tasks": items,
        "total_count": total,
        "truncated": total > limit,
        "phi_redacted": !can_view_patient,
    });
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_list_schedule_queues(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ListScheduleQueuesArgs = parse_args("list_schedule_queues", args_value)?;
    let target_office = clean_opt(args.office_id.as_deref()).or(client.office_id.as_deref());
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let reader = Reader {
        user_id: &client.acting_user_id,
    };

    let mut payload = match args.queue.as_str() {
        "waitlist" => {
            require_gate(
                db,
                client,
                &[Permission::ScheduleView],
                target_office,
                false,
            )?;
            let office_id = resolve_single_office(db, client, args.office_id.as_deref())?;
            require_gate(
                db,
                client,
                &[Permission::ScheduleView],
                Some(&office_id),
                false,
            )?;
            let can_view_patient =
                caller_holds_all(db, client, &[Permission::PatientView], Some(&office_id))
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            let board = waitlist_policy::list_waitlist(db, &reader, &office_id)
                .map_err(map_command_error)?;
            let total = board.entries.len();
            let entries: Vec<Value> = board
                .entries
                .into_iter()
                .take(limit)
                .map(|e| {
                    let mut row = json!({
                        "entry_id": e.id,
                        "office_id": e.office_id,
                        "provider_name": e.provider_name,
                        "appointment_type_name": e.appointment_type_name,
                        "needed_minutes": e.needed_minutes,
                        "priority": e.priority.as_str(),
                        "status": e.status,
                        "added_at": e.added_at,
                    });
                    if can_view_patient {
                        row["patient_id"] = Value::String(e.patient_id);
                        row["chart_id"] = Value::String(e.chart_id);
                        row["patient_name"] =
                            Value::String(format_name_for_mode(&e.patient_name, mode));
                        if mode == PhiDisclosureMode::Full {
                            row["notes"] = e.notes.map(Value::String).unwrap_or(Value::Null);
                        }
                    }
                    row
                })
                .collect();
            json!({
                "queue": "waitlist",
                "office_id": board.office_id,
                "items": entries,
                "pending_offers_count": board.offers.len(),
                "total_count": total,
                "truncated": total > limit,
                "phi_redacted": !can_view_patient,
            })
        }
        "cancelled_visits" => {
            require_gate(
                db,
                client,
                &[Permission::ScheduleView],
                target_office,
                false,
            )?;
            let can_view_patient =
                caller_holds_all(db, client, &[Permission::PatientView], target_office)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            let visits = schedule::cancelled_visits(db, &reader).map_err(map_command_error)?;
            let filtered: Vec<_> = visits
                .into_iter()
                .filter(|v| target_office.is_none_or(|o| v.office_id == o))
                .collect();
            let total = filtered.len();
            let items: Vec<Value> = filtered
                .into_iter()
                .take(limit)
                .map(|v| {
                    let mut row = json!({
                        "appointment_id": v.appointment_id,
                        "office_id": v.office_id,
                        "starts_local": v.starts_local,
                        "ends_local": v.ends_local,
                        "status": v.status.as_str(),
                        "cancel_reason": v.cancel_reason.map(|r| r.as_str()),
                        "appointment_type_id": v.appointment_type_id,
                    });
                    if can_view_patient {
                        row["patient_id"] = Value::String(v.patient_id);
                        row["chart_id"] = Value::String(v.chart_id);
                        row["patient_name"] =
                            Value::String(format_name_for_mode(&v.patient_name, mode));
                    }
                    row
                })
                .collect();
            json!({
                "queue": "cancelled_visits",
                "items": items,
                "total_count": total,
                "truncated": total > limit,
                "phi_redacted": !can_view_patient,
            })
        }
        "short_notice" => {
            require_gate(
                db,
                client,
                &[Permission::ScheduleView],
                target_office,
                false,
            )?;
            let can_view_patient =
                caller_holds_all(db, client, &[Permission::PatientView], target_office)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            let rows = lists::short_notice(db, &reader).map_err(map_command_error)?;
            let filtered: Vec<_> = rows
                .into_iter()
                .filter(|r| target_office.is_none_or(|o| r.office_id == o))
                .collect();
            let total = filtered.len();
            let items: Vec<Value> = filtered
                .into_iter()
                .take(limit)
                .map(|r| {
                    let mut row = json!({
                        "appointment_id": r.appointment_id,
                        "office_id": r.office_id,
                        "starts_local": r.starts_local,
                        "item_count": r.items.len(),
                    });
                    if can_view_patient {
                        row["chart_id"] = Value::String(r.chart_id);
                    }
                    row
                })
                .collect();
            json!({
                "queue": "short_notice",
                "items": items,
                "total_count": total,
                "truncated": total > limit,
                "phi_redacted": !can_view_patient,
            })
        }
        "lab_deliveries" => {
            require_gate(
                db,
                client,
                &[Permission::ScheduleView],
                target_office,
                false,
            )?;
            let can_view_patient =
                caller_holds_all(db, client, &[Permission::PatientView], target_office)
                    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            let rows = lists::lab_cases_by_delivery_date(db, &reader).map_err(map_command_error)?;
            let filtered: Vec<_> = rows
                .into_iter()
                .filter(|r| target_office.is_none_or(|o| r.office_id == o))
                .collect();
            let total = filtered.len();
            let items: Vec<Value> = filtered
                .into_iter()
                .take(limit)
                .map(|r| {
                    let mut row = json!({
                        "lab_case_id": r.lab_case_id,
                        "office_id": r.office_id,
                        "appointment_id": r.appointment_id,
                        "delivery_starts_local": r.delivery_starts_local,
                        "appointment_status": r.appointment_status,
                        "due_on": date_text(r.due_on),
                        "stage": r.stage,
                    });
                    if can_view_patient {
                        row["chart_id"] = Value::String(r.chart_id);
                    }
                    row
                })
                .collect();
            json!({
                "queue": "lab_deliveries",
                "items": items,
                "total_count": total,
                "truncated": total > limit,
                "phi_redacted": !can_view_patient,
            })
        }
        other => {
            return Err(ToolCallError::InvalidParams(format!(
                "Unknown schedule queue '{other}'."
            )));
        }
    };
    finalize_phi_payload(&mut payload, mode);
    Ok(payload)
}
