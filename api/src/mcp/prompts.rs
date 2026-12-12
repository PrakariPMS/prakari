use prakari::api_clients::AuthenticatedApiClient;
use prakari::db::{Db, DbError};
use prakari::permissions::Permission;
use serde_json::{Map, Value};

use crate::mcp::auth::{caller_holds_all, caller_holds_any};
use crate::mcp::protocol::{
    PromptArgument, PromptContent, PromptGetResult, PromptMessage, PromptSpec,
};
use crate::mcp::tools::ToolCallError;

struct RegisteredPrompt {
    spec: PromptSpec,
    required_all: &'static [Permission],
    required_any: &'static [Permission],
}

fn registered_prompts() -> Vec<RegisteredPrompt> {
    vec![
        RegisteredPrompt {
            spec: PromptSpec {
                name: "morning_huddle",
                description: "Prepare a concise 5-minute morning team huddle brief covering scheduled production vs. goal, schedule utilization, yesterday's outcomes, unconfirmed/alert/lab risks, and open gaps.",
                arguments: vec![
                    PromptArgument {
                        name: "office_id",
                        description: "Optional office ULID (discovered via get_practice_overview if omitted).",
                        required: false,
                    },
                    PromptArgument {
                        name: "date",
                        description: "Optional YYYY-MM-DD building date (defaults to office today).",
                        required: false,
                    },
                ],
            },
            required_all: &[Permission::ScheduleView],
            required_any: &[],
        },
        RegisteredPrompt {
            spec: PromptSpec {
                name: "monthly_business_review",
                description: "Run an executive dental practice KPI review comparing production, collections, provider productivity, AR aging, case acceptance, hygiene reappointment, schedule utilization, and PPO write-offs against targets and the prior period.",
                arguments: vec![
                    PromptArgument {
                        name: "period",
                        description: "Optional period name (this_month, last_month, this_quarter, last_quarter, trailing_90_days, last_6_months, last_12_months).",
                        required: false,
                    },
                    PromptArgument {
                        name: "office_id",
                        description: "Optional office ULID filter.",
                        required: false,
                    },
                ],
            },
            required_all: &[Permission::ReportProduction],
            required_any: &[],
        },
        RegisteredPrompt {
            spec: PromptSpec {
                name: "ar_and_claims_audit",
                description: "Audit revenue cycle health across AR aging buckets, outstanding claims, denials, aged unbilled procedures, payer variance, unapplied payments, and credit balances.",
                arguments: vec![PromptArgument {
                    name: "office_id",
                    description: "Optional office ULID filter.",
                    required: false,
                }],
            },
            required_all: &[],
            required_any: &[Permission::ReportFinancial, Permission::ClaimView],
        },
        RegisteredPrompt {
            spec: PromptSpec {
                name: "fill_the_schedule",
                description: "Build a prioritized front-desk call list to fill upcoming openings using due recall candidates, accepted unscheduled treatment, waitlist, cancelled visits, and no-show trends.",
                arguments: vec![PromptArgument {
                    name: "office_id",
                    description: "Optional office ULID filter.",
                    required: false,
                }],
            },
            required_all: &[Permission::ScheduleView],
            required_any: &[],
        },
        RegisteredPrompt {
            spec: PromptSpec {
                name: "patient_previsit_brief",
                description: "Assemble a chairside pre-visit summary for a specific patient covering demographics, upcoming visit, recall, medical alerts/allergies, perio status, open treatment plan, ledger balance, and open claims.",
                arguments: vec![PromptArgument {
                    name: "patient_query",
                    description: "Patient name, chart number, or patient ULID.",
                    required: true,
                }],
            },
            required_all: &[Permission::PatientView],
            required_any: &[],
        },
    ]
}

fn prompt_allowed(
    db: &Db,
    client: &AuthenticatedApiClient,
    prompt: &RegisteredPrompt,
) -> Result<bool, DbError> {
    if !prompt.required_all.is_empty() && !caller_holds_all(db, client, prompt.required_all, None)?
    {
        return Ok(false);
    }
    Ok(prompt.required_any.is_empty() || caller_holds_any(db, client, prompt.required_any, None)?)
}

pub fn list_prompts(db: &Db, client: &AuthenticatedApiClient) -> Result<Vec<PromptSpec>, DbError> {
    let mut visible = Vec::new();
    for prompt in registered_prompts() {
        if prompt_allowed(db, client, &prompt)? {
            visible.push(prompt.spec);
        }
    }
    Ok(visible)
}

fn opt_str_arg<'a>(arguments: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn get_prompt(
    db: &Db,
    client: &AuthenticatedApiClient,
    name: &str,
    arguments: &Map<String, Value>,
) -> Result<PromptGetResult, ToolCallError> {
    let prompts = registered_prompts();
    let Some(prompt) = prompts.into_iter().find(|p| p.spec.name == name) else {
        return Err(ToolCallError::InvalidParams(format!(
            "Unknown MCP prompt '{name}'."
        )));
    };
    let allowed = prompt_allowed(db, client, &prompt)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !allowed {
        return Err(ToolCallError::Forbidden(
            "Caller lacks required permission for this prompt.".to_string(),
        ));
    }

    let office_hint = opt_str_arg(arguments, "office_id")
        .map(|id| format!("Target office_id: `{id}`."))
        .unwrap_or_else(|| {
            "If `office_id` is not specified, call `get_practice_overview` first to identify the office ULID(s).".to_string()
        });

    let text = match name {
        "morning_huddle" => {
            let date_hint = opt_str_arg(arguments, "date")
                .map(|d| format!("Target building date: `{d}`."))
                .unwrap_or_else(|| "Target date: today (office building day).".to_string());
            format!(
                "Prepare a crisp 5-minute dental morning huddle brief.\n\
                 {office_hint} {date_hint}\n\n\
                 Steps:\n\
                 1. Call `get_morning_huddle` for scheduled production vs. goal, utilization, yesterday's outcomes, and visit flags.\n\
                 2. Call `list_daily_exceptions` for urgent/important operational issues (unconfirmed visits, overdue labs, unacknowledged medical alerts, aged claims, overdue tasks).\n\
                 3. Call `get_day_schedule` to inspect chair/provider gaps and key visits.\n\n\
                 Format money as dollars (divide integer cents by 100) and percentages from basis points (divide by 100). Highlight top 3 action items for the team before the first patient arrives."
            )
        }
        "monthly_business_review" => {
            let period_hint = opt_str_arg(arguments, "period")
                .map(|p| format!("Requested period: `{p}`."))
                .unwrap_or_else(|| {
                    "Default period: `last_month` (or `this_month` if requested).".to_string()
                });
            format!(
                "Conduct an executive dental practice business review.\n\
                 {office_hint} {period_hint}\n\n\
                 Steps:\n\
                 1. Call `get_practice_scorecard` for period-over-period KPIs and practice goals.\n\
                 2. Call `list_practice_reports` to confirm authorized reports, then call `run_practice_report` for available reports among: `production_collections`, `provider_productivity`, `ar_aging`, `case_acceptance`, `hygiene`, `schedule_utilization`, `no_shows`, `new_patients`, and `write_offs`.\n\n\
                 Present an executive summary with dollar figures (cents / 100), percentages (basis points / 100), variance vs. prior period and target, and the top 3 highest-leverage operational recommendations."
            )
        }
        "ar_and_claims_audit" => {
            format!(
                "Perform a revenue cycle and accounts receivable audit.\n\
                 {office_hint}\n\n\
                 Steps:\n\
                 1. Call `list_practice_reports` to confirm which financial/claims reports are authorized.\n\
                 2. Call `run_practice_report` on authorized reports among: `ar_aging`, `outstanding_claims` (group_by `bucket` and `carrier`), `denials`, `aged_unbilled`, `payer_variance`, `unapplied_payments`, `credit_balances`, and `payment_plans`.\n\n\
                 Quantify total AR, 90+ day AR share, stuck insurance money vs. patient balances, and rank concrete recovery actions by dollar impact."
            )
        }
        "fill_the_schedule" => {
            format!(
                "Build a prioritized front-desk call list to fill open chair time.\n\
                 {office_hint}\n\n\
                 Steps:\n\
                 1. Call `get_day_schedule` (or `get_morning_huddle`) to quantify open chair minutes.\n\
                 2. Call `list_schedule_queues` with `queue: \"waitlist\"`, `\"cancelled_visits\"`, and `\"short_notice\"`.\n\
                 3. Call `find_recall_candidates` and (if authorized) `find_unscheduled_treatment`.\n\n\
                 Group outreach targets by urgency and expected production value. Respect any `phi_redacted` notice if patient names are withheld."
            )
        }
        "patient_previsit_brief" => {
            let Some(query) = opt_str_arg(arguments, "patient_query") else {
                return Err(ToolCallError::InvalidParams(
                    "patient_previsit_brief requires a non-empty 'patient_query' argument."
                        .to_string(),
                ));
            };
            format!(
                "Assemble a chairside pre-visit clinical and financial brief for patient query `{query}`.\n\n\
                 Steps:\n\
                 1. Resolve the patient via `search_patients` (or directly via `get_patient_summary` if `{query}` is already a patient ULID). If multiple matches exist, list them and ask which patient is intended.\n\
                 2. Call `get_patient_summary` for demographics, coverage, recall, upcoming visit, balance, and open plan summary.\n\
                 3. If authorized, call `get_patient_clinical_record` (medical_history, perio, procedures, prescriptions, referrals, notes), `get_patient_ledger`, and `get_claim_followup_context`.\n\n\
                 Summarize: medical alerts/allergies first, then clinical/perio status, open treatment plan (noting Estimate / From EOB / Unknown basis), account balance split, and any open claims or lab cases."
            )
        }
        _ => unreachable!(),
    };

    Ok(PromptGetResult {
        description: prompt.spec.description.to_string(),
        messages: vec![PromptMessage {
            role: "user",
            content: PromptContent::Text { text },
        }],
    })
}
