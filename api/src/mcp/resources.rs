use prakari::api_clients::AuthenticatedApiClient;
use prakari::db::{Db, DbError};

use crate::mcp::auth::caller_holds_any;
use crate::mcp::practice_tools::{
    OVERVIEW_ANY_PERMS, REPORT_ANY_PERMS, build_practice_overview, build_reports_catalog,
};
use crate::mcp::protocol::{ResourceContents, ResourceReadResult, ResourceSpec};
use crate::mcp::tools::ToolCallError;
use crate::store::Store;

pub const URI_PRACTICE_OVERVIEW: &str = "prakari://practice/overview";
pub const URI_REPORTS_CATALOG: &str = "prakari://reports/catalog";
pub const URI_PRACTICE_GLOSSARY: &str = "prakari://practice/glossary";

const PRACTICE_GLOSSARY_MARKDOWN: &str = "\
# Prakari Domain & Analytics Glossary

## Money & Units
- All monetary fields ending in `_cents` (and `money_cents` report columns) are **integer cents**. Divide by 100 to display dollars (e.g., `125000` = `$1,250.00`).
- All percentage fields ending in `_bp` (and `percent_bp` report columns) are **integer basis points** (`10000` = `100.0%`, `9525` = `95.25%`).
- **Gross production**: Fees charged for completed procedures in the period.
- **Adjustments**: Contractual PPO write-offs and discounts posted in the period.
- **Net production**: Gross production less adjustments.
- **Net collections**: Patient and insurance receipts less refunds and carrier recoupments.

## Insurance & Estimate Basis
Every shown estimate or insurance figure carries a structured **basis**:
- **Estimate**: Calculated from the insurance plan's terms, fee schedule, deductible, and remaining annual maximum.
- **From EOB**: What the payer explicitly stated on an adjudicated claim / EOB.
- **Unknown**: No reliable estimate could be calculated (always includes the reason).
- A recorded or posted ledger amount has no basis — it is accounting fact.

## Dates & Timezones
- **Building day**: The local calendar date in an office's building timezone. Used for appointments, day book, morning huddle, day sheet, and office-tied postings.
- **Practice day**: The local calendar date in the practice's timezone. Used for practice-wide rules such as period close and role assignments.

## Accounts Receivable (AR) Buckets
- AR aging splits open receivables into `0-30`, `31-60`, `61-90`, and `90+` days, separated into **Patient**, **Insurance** (pending claims + unsubmitted estimates), and **Write-off** (expected contractual write-offs held until payer adjudication).

## Privacy & PHI Boundaries
- Read-only analytics tokens without `patient.view` automatically redact PHI columns and patient IDs (`phi_redacted: true`).
- Never fabricate ULIDs: call `get_practice_overview` for office/provider/operatory IDs and `search_patients` for patient/chart IDs.
";

pub fn list_resources(
    db: &Db,
    client: &AuthenticatedApiClient,
) -> Result<Vec<ResourceSpec>, DbError> {
    let mut specs = Vec::new();
    if caller_holds_any(db, client, OVERVIEW_ANY_PERMS, None)? {
        specs.push(ResourceSpec {
            uri: URI_PRACTICE_OVERVIEW,
            name: "Practice overview",
            description: "Non-PHI practice metadata: practice name, timezone, offices, active providers, operatories, appointment types, and analytics goals.",
            mime_type: "application/json",
        });
    }
    if caller_holds_any(db, client, REPORT_ANY_PERMS, None)? {
        specs.push(ResourceSpec {
            uri: URI_REPORTS_CATALOG,
            name: "Practice reports catalog",
            description: "Authorized Prakari report definitions, filters, group_by options, and PHI indicators.",
            mime_type: "application/json",
        });
    }
    specs.push(ResourceSpec {
        uri: URI_PRACTICE_GLOSSARY,
        name: "Prakari domain glossary",
        description: "Definitions for Prakari money units (cents, basis points), Estimate/From EOB/Unknown basis, building vs practice day, and AR aging buckets.",
        mime_type: "text/markdown",
    });
    Ok(specs)
}

pub async fn read_resource(
    store: &Store,
    client: AuthenticatedApiClient,
    uri: String,
) -> Result<ResourceReadResult, ToolCallError> {
    match uri.as_str() {
        URI_PRACTICE_OVERVIEW => {
            let value = store
                .call(move |db| build_practice_overview(db, &client, None, &[]))
                .await
                .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))??;
            let text = serde_json::to_string_pretty(&value)
                .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            Ok(ResourceReadResult {
                contents: vec![ResourceContents {
                    uri,
                    mime_type: "application/json",
                    text,
                }],
            })
        }
        URI_REPORTS_CATALOG => {
            let value = store
                .call(move |db| build_reports_catalog(db, &client, None))
                .await
                .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))??;
            let text = serde_json::to_string_pretty(&value)
                .map_err(|err| ToolCallError::Internal(err.to_string()))?;
            Ok(ResourceReadResult {
                contents: vec![ResourceContents {
                    uri,
                    mime_type: "application/json",
                    text,
                }],
            })
        }
        URI_PRACTICE_GLOSSARY => Ok(ResourceReadResult {
            contents: vec![ResourceContents {
                uri,
                mime_type: "text/markdown",
                text: PRACTICE_GLOSSARY_MARKDOWN.to_string(),
            }],
        }),
        other => Err(ToolCallError::InvalidParams(format!(
            "Unknown resource URI '{other}'."
        ))),
    }
}
