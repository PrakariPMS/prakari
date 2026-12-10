# MCP design: Streamable HTTP `/mcp`, practice Q&A tools, prompts, resources, and SEP-3415 Events

- Status: Accepted
- Date: 2026-12-10
- Decider: project owner
- Relates to: [ADR 0001](adr/0001-frontend-architecture.md), [ADR 0002](adr/0002-office-deployment.md), [ADR 0005](adr/0005-event-store-access.md), [ADR 0009](adr/0009-day-book-live-updates.md), [ADR 0011](adr/0011-lan-tls.md), [ADR 0022](adr/0022-domain-event-log.md), [Connect an AI assistant](connect-ai-assistant.md), [Permissions](design/permissions.md), [Data model](data-model.md)

Dentist-facing AI assistants (Claude Desktop, Claude Code, Cursor, local LLMs, and Streamable HTTP clients) and external workflow runtimes connect to the same `prakari-server` Rust process that owns the SQLite database file. This document defines the Streamable HTTP `/mcp` transport, scoped authentication and audit rules, practice Q&A and workflow tool contracts, MCP prompts and resources, error taxonomy, and SEP-3415 MCP Events semantics.

## 1. Transport and deployment shape

1. **Streamable HTTP on the office server.** The `api` crate mounts `POST /mcp` (JSON-RPC 2.0 request/response, `notifications/*` returning `202 Accepted`, and `events/stream` SSE push) and `DELETE /mcp` (`204 No Content` session teardown) on the same router as the office UI. `GET /mcp` returns `405 Method Not Allowed` with `Allow: POST, DELETE`. `initialize` mints an opaque `Mcp-Session-Id` response header bound in memory to the authenticated `api_client` (never persisted to SQLite).
2. **Protocol negotiation & capabilities.** `initialize` supports MCP protocol versions `2025-06-18` (default) and `2025-03-26`, echoing the client's requested version when supported. It advertises `tools`, `prompts`, `resources`, and `events` capabilities plus server `instructions` describing Prakari units (integer cents, integer basis points), ULID discovery, insurance basis (`Estimate` / `From EOB` / `Unknown`), building vs. practice day, default HIPAA-sanitized disclosure, and PHI boundaries. MCP requests accept optional `_meta` while enforcing strict `deny_unknown_fields` on all other fields.
3. **Single-writer serialization & report lane.** Every `/mcp` request dispatches through `Store` (`api/src/store.rs`) onto `prakari` core functions. Heavy report queries (`run_practice_report`) execute on `Store::report` (dedicated read-only snapshot connection) and audit on `Store::report_write` so practice Q&A never blocks the office day book. The MCP layer never opens SQLite directly and contains no domain business rules.
4. **Optional thin stdio proxy.** Local MCP hosts that require stdio connect through `prakari-admin mcp-stdio --url <url> [--token <token>] [--ca-cert <path>]` (or the standalone `prakari-mcp-stdio` binary), reading `PRAKARI_MCP_TOKEN` and `PRAKARI_MCP_CA_CERT` from the environment as fallbacks. The proxy supports both `http://` and `https://` (including ADR 0011 LAN TLS and optional custom CA bundles), captures and forwards `Mcp-Session-Id`, sends `DELETE /mcp` on EOF, and never opens SQLite or document shares.
5. **Origin boundary.** `/mcp` is authenticated by an explicit bearer credential (`Authorization: Bearer pk_live_...` or `pk_sandbox_...`, case-insensitive `Bearer` scheme), not browser cookies, so browser CSRF/origin coupling does not apply.

### Shapes explicitly set aside

- **A separate database-owning MCP process** violates ADR 0002's single-writer rule.
- **Raw SQL or table-shaped CRUD tools** let callers bypass lifecycle transitions, money invariants, existence-leak protections, and transactional audit logging. Every MCP tool wraps an existing core `prakari` read or command.

## 2. Caller identity, RBAC, rate limiting, and audit

1. **Scoped bearer credentials (`api_client`).** Each MCP client authenticates with a bearer token created by a `security.admin` holder (`create_api_client`, stored as SHA-256 hash in `api_client`). Each client carries:
   - `acting_user_id` (`REFERENCES user (id)`): the Practice user identity recorded in `command.user_id` and `audit_event.user_id` (defaults to the creating admin when omitted, or can be bound to a dedicated non-human user).
   - Explicit `scopes` (subset of Prakari's closed 44-permission list in `src/permissions.rs`).
   - Optional `office_id` restriction (when set, requests targeting another office are refused).
   - `rate_limit_per_minute` (enforced before executing tools; exceeded limit answers HTTP `429 Too Many Requests` with `Retry-After`).
   - `sandbox` flag (`pk_sandbox_*` tokens): read tools succeed normally; mutating tools are refused in sandbox mode (`sandbox_write_blocked`) and hidden from `tools/list`. Read-only AI assistant tokens are issued with `sandbox: true` as defense-in-depth.
2. **Privacy tiers & HIPAA-sanitized default for dentist AI assistants:**
   - **Practice Analytics (No PHI · Read-Only):** `sandbox: true`, scopes `["report.production", "report.financial"]`. Exposes `get_practice_overview`, `get_practice_scorecard`, `get_day_sheet`, `list_practice_reports`, `run_practice_report`, `find_unscheduled_treatment`, and non-PHI resources/prompts. Without `patient.view`, `set_session_phi_mode` is hidden/forbidden and all PHI columns (`Column.phi == true`), patient names, patient IDs, and patient-level report drill-downs are stripped or refused (`phi_redacted: true`).
   - **Full Practice Q&A (HIPAA-Sanitized Default · Read-Only):** `sandbox: true`, scopes `["patient.view", "schedule.view", "chart.view", "note.view", "money.view_ledger", "claim.view", "report.production", "report.financial", "setup.catalog"]`. Omits `phi.export`, `phi.view_identifiers`, `security.audit_view`, `breakglass.use`, and all write scopes.
   - **Per-session HIPAA disclosure modes (`Mcp-Session-Id`):** Every new MCP session (and any stateless call without `Mcp-Session-Id`) starts in `sanitized` mode. Patient-bearing tool responses include `"phi_disclosure_mode": "sanitized" | "first_last_initial" | "full"` and `"phi_sanitized": true | false`:
     - **`sanitized` (default):** Patient names → initials (`"J. S."`), `birth_date` → birth year only (`"1984"`), `chart_number` → masked (`"****1042"`), phone/email/address/SSN/member ID redacted or masked, and free-text clinical note bodies withheld. Opaque `patient_id` ULIDs are kept only when `patient.view` is held so the assistant can chain tools.
     - **`first_last_initial` (doctor session override):** Patient names → first name + last initial (`"Jane S."`); direct identifiers and free-text clinical note bodies remain masked/withheld.
     - **`full` (doctor session override):** Full patient names, DOB, chart number, and clinical note text within the caller's existing RBAC intersection (`member_id` / `responsible_person_id` still require `phi.export`).
     - Elevating above `sanitized` requires calling `set_session_phi_mode` with an active `Mcp-Session-Id`, `confirmed_by_doctor: true`, and a non-blank `reason`. Overrides auto-expire after `duration_minutes` (default `30`, max `60`), revert immediately on `DELETE /mcp`, and are recorded in `api_client_log`. Cross-client `Mcp-Session-Id` reuse is refused with `403` / `forbidden`.
3. **Effective authority is the intersection.** A tool, prompt, or resource executes only if **both** (a) the `api_client` token's `scopes` (and optional `office_id`) permit every required permission at the target office, **and** (b) the bound `acting_user_id` passes the core `prakari` permission check inside the domain function. Tool annotations (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) are purely advisory metadata; the server never trusts client hints to skip authorization.
4. **Strict `401` vs. `403` split (zero existence leaks).**
   - Missing, malformed, unknown, or revoked bearer tokens fail with HTTP `401 Unauthorized` (with `WWW-Authenticate: Bearer`) before any core function or database lookup runs.
   - A valid token that lacks the tool's required scope, targets an unpermitted office, or whose bound acting user lacks the core permission fails with JSON-RPC error `-32003` (`data.code: "forbidden"`) before any entity lookup, leaving the database unchanged (aside from the denied audit row and `api_client_log` entry).
   - `tools/list`, `prompts/list`, and `resources/list` filter their catalogs to items permitted by the caller's scopes and acting user permissions.
5. **Dual audit trail.** Every `/mcp` HTTP call records an operational entry in `api_client_log` (`method`, `path`, `status`, `rate_limited`, `occurred_at`), and every core read or write invoked by a tool writes its standard transactional `audit_event` (and `command` row on writes) inside the core operation's transaction.
6. **Break-glass excluded.** `breakglass.use` is never exposed as an MCP tool; emergency access remains a human-only workflow with documented reason and mandatory review.

## 3. Tool catalog and invariants

All MCP tools follow five invariants:

1. **Workflow-shaped, bounded inputs and outputs.** Tools answer concrete clinical, scheduling, billing, or business-intelligence workflows with bounded result sizes (`limit` clamped) and strict JSON Schemas (`additionalProperties: false` / `#[serde(deny_unknown_fields)]`).
2. **ULID identifiers only for writes.** Every mutating tool identifies records by ULIDs returned by read tools; a patient name is never accepted as a write key.
3. **Mandatory `idempotency_key` on every write.** Every mutating tool requires a non-blank `idempotency_key`. Replaying the same key with the same payload returns the stored result with zero duplicate rows; reusing a key with a different payload fails with `idempotency_key_reused`.
4. **PHI minimization & HIPAA sanitization.** Read tools omit PHI columns, patient names, and patient IDs when the caller lacks `patient.view` (`phi_redacted: true`), default to HIPAA-sanitized disclosure (`sanitized`: initials, birth year, masked chart/member IDs, clinical note bodies withheld) per session unless explicitly elevated by the doctor via `set_session_phi_mode`, mask `member_id` unless both `phi.export` and `full` mode are active, and honor per-section permissions (`schedule.view`, `chart.view`, `note.view`, `money.view_ledger`).
5. **Single transaction per command.** Each write tool invokes a single core `prakari` command (or atomic core flow) so domain state, `command`, `audit_event`, and `domain_event` commit or roll back together.

### Read tools — Practice Q&A, clinical & operations

| Tool | Core operation | Required permission(s) |
|---|---|---|
| `set_session_phi_mode` | In-memory `McpSessionStore::set_mode` + `api_clients::record_api_client_log` (allowed on `sandbox: true` read-only tokens; no domain DB write) | `patient.view` (plus active `Mcp-Session-Id`, `confirmed_by_doctor: true`, and non-blank `reason` to elevate) |
| `get_practice_overview` | `organization::practice_summary` + `list_offices` + `list_office_providers` + `list_office_operatories` + `practice_preferences::analytics_goals` (+ optional catalogs) | Any of `report.production`, `report.financial`, `schedule.view` (appointment types require `schedule.view`; optional catalogs gated individually) |
| `get_practice_scorecard` | `analytics::practice_scorecard` | `report.production` (financial KPIs gated on `report.financial`) |
| `get_morning_huddle` | `analytics::morning_huddle` | `schedule.view` at office (highlight patient names follow session HIPAA mode; redacted without `patient.view`) |
| `get_day_schedule` | `day_book::day_book` | `schedule.view` at office (patient names/DOB/chart# follow session HIPAA mode & require `patient.view`; clinical alerts require `chart.view`; balances require `money.view_ledger`) |
| `get_day_sheet` | `day_sheet::day_sheet` | `report.production` + `report.financial` at office (zero PHI) |
| `list_practice_reports` | `reports::catalog::index` (+ `DAY_END_REPORTS`) | Any report permission (filtered by intersection RBAC) |
| `run_practice_report` | `reports::catalog::read_for_audit` + `PendingReport::finish` (on `Store::report` + `Store::report_write`) | Report's `def.permission` (`Column.phi` cells follow session HIPAA mode; stripped & `drill` refused without `patient.view`) |
| `list_clinical_findings` | `clinical::list_clinical_findings` | `chart.view` (clinical diagnoses & staged periodontitis by date/range; patient names follow session HIPAA mode and are omitted without `patient.view`) |
| `search_patients` | `patients::search_matching_people` / `patients::search_people` | `patient.view` (names/DOB/chart# follow session HIPAA mode; `next_visit` gated on `schedule.view`) |
| `get_patient_summary` | `patients::patient_by_id` + `chart_summary::chart_summary` + `estimates::patient_estimate` | `patient.view` (optional sections gated on `schedule.view`, `chart.view`, `money.view_ledger`; names/DOB/chart# follow session HIPAA mode; member IDs masked unless `phi.export` + `full` mode) |
| `get_patient_ledger` | `receipts::patient_ledger` | `money.view_ledger` (+ `patient.view` when token is office-scoped; display name follows session HIPAA mode; responsible ID masked unless `phi.export` + `full` mode) |
| `get_patient_clinical_record` | `history::medical_history`, `perio::list_perio_exams`, `chart_state::chart_entries`, `prescriptions::list_prescriptions`, `referrals::list_outgoing_referrals`, `notes::chart_notes` | `chart.view` and/or `note.view` (per-section gating with `withheld_sections`; free-text clinical note bodies withheld unless session mode is `full`; `patient.view` when resolving by `patient_id`) |
| `calculate_treatment_estimate` | `estimates::patient_estimate` | `chart.view` |
| `get_claim_followup_context` | `claims::patient_claims` | `claim.view` |
| `find_openings` | `schedule::booking_openings` | `schedule.view` at office |
| `find_recall_candidates` | `lists::due_recall` | `schedule.view` (patient names/IDs redacted without `patient.view`) |
| `find_unscheduled_treatment` | `reports::catalog::read_for_audit("unscheduled_treatment")` | `report.production` (patient names redacted without `patient.view`) |
| `list_daily_exceptions` | `exceptions::daily_exceptions` | `schedule.view` (per-category permissions applied inside core; patient IDs/names redacted without `patient.view`) |
| `list_staff_tasks` | `tasks::list_tasks` | `schedule.view` (`patient.view` when filtering by `patient_id` or showing patient names) |
| `list_schedule_queues` | `waitlist_policy::list_waitlist`, `schedule::cancelled_visits`, `lists::short_notice`, `lists::lab_cases_by_delivery_date` | `schedule.view` (patient names/IDs redacted without `patient.view`) |
| `list_workflow_recipes` | Workflow schema & recipe catalog | `setup.office` |
| `validate_workflow_rule_draft` | `workflows::criteria::validate_rule_spec` | `setup.office` |
| `preview_workflow_rule_draft` | `workflows::preview::preview_workflow_rule` | `setup.office` |
| `inspect_workflow_runs` | `workflows::list_workflow_runs` / `workflows::get_workflow_run` | `setup.office` |

### Write tools (all require `idempotency_key`, live non-sandbox token)

| Tool | Core operation | Required permission(s) |
|---|---|---|
| `reserve_appointment` | `schedule::book_appointment` | `schedule.book` (at target `office_id`) |
| `queue_patient_message` | `messaging::queue_patient_message` | `patient.edit` |
| `create_staff_task` | `tasks::create_staff_task` | `patient.edit` (plus `patient.view` when linking a patient/entity) |
| `record_recall_contact` | `outreach::record_recall_contact` | `patient.edit` + `schedule.view` |
| `prepare_claim_submission` | `claims::scrub_claim` (+ optional `claims::attach_claim_documents`) | `claim.prepare` + `claim.view` |
| `create_sales_tax_adjustment` | `adjustments::post_patient_adjustment` (charge adjustment) | `money.adjust` (at target `office_id`) |
| `create_discount_plan_adjustment` | `adjustments::post_patient_adjustment` (credit/courtesy adjustment) | `money.adjust` (at target `office_id`) |
| `propose_workflow_rule_version` | `workflows::preview_workflow_rule` + `workflows::create_workflow_rule_draft` / `save_workflow_rule_version` (+ optional `submit_rule_for_approval`); **refuses direct activation** (`mcp_direct_activation_forbidden`) | `setup.office` |

### MCP Resources (`resources/list`, `resources/read`, `resources/templates/list`)

All resources contain **zero PHI**:

| URI | MIME type | Required permission(s) | Contents |
|---|---|---|---|
| `prakari://practice/overview` | `application/json` | Any of `report.production`, `report.financial`, `schedule.view` | Practice name, timezone, practice today, offices, active providers, operatories, appointment types, analytics goals |
| `prakari://reports/catalog` | `application/json` | Any report permission | Caller-authorized report definitions, filters, `group_by` options, PHI flags |
| `prakari://practice/glossary` | `text/markdown` | Any valid token | Prakari domain glossary (cents/basis points, insurance basis, building vs. practice day, AR buckets) |

### MCP Prompts (`prompts/list`, `prompts/get`)

| Prompt | Arguments | Required permission(s) | Purpose |
|---|---|---|---|
| `morning_huddle` | `office_id?`, `date?` | `schedule.view` | 5-minute daily huddle brief (production vs. goal, exceptions, schedule gaps) |
| `monthly_business_review` | `period?`, `office_id?` | `report.production` | Executive KPI review across scorecard + key production/financial reports |
| `ar_and_claims_audit` | `office_id?` | `report.financial` or `claim.view` | Revenue cycle audit across AR aging, claims, denials, unbilled, and credits |
| `fill_the_schedule` | `office_id?` | `schedule.view` | Prioritized front-desk call list (recall, unscheduled treatment, waitlist, cancellations) |
| `patient_previsit_brief` | `patient_query` (required) | `patient.view` | Chairside pre-visit clinical + financial brief for one patient |

### Error taxonomy

| Condition | HTTP status | JSON-RPC `error.code` | `error.data.code` |
|---|---|---|---|
| Missing / invalid / revoked bearer token | `401` (`WWW-Authenticate: Bearer`) | — (rejected before JSON-RPC) | `unauthorized` |
| Rate limit exceeded | `429` (`Retry-After`) | — | `rate_limited` |
| Malformed JSON / invalid JSON-RPC envelope | `400` | `-32700` / `-32600` | `invalid_request` |
| Unknown JSON-RPC method | `200` | `-32601` | `method_not_found` |
| Unknown tool/prompt/resource or schema / unknown-field failure | `200` | `-32602` | `invalid_params` |
| Missing scope, unpermitted office, or acting user denied | `200` | `-32003` | `forbidden` |
| Sandbox token attempting a write tool | `200` | `-32003` | `sandbox_write_blocked` |
| Idempotency key reused with different payload | `200` | `-32009` | `idempotency_key_reused` |
| Domain refusal (conflict, consent blocked, scrub failure, lifecycle) | `200` | `-32010` | specific domain refusal code |

## 4. MCP Events (SEP-3415)

MCP Events exposes Prakari's transactional `domain_event` log ([ADR 0022](adr/0022-domain-event-log.md)) to subscribed workflow runtimes and agents without polling tables.

1. **Discoverable event catalog.** `events/catalog` returns the 16 canonical v1 event types (`appointment.booked`, `appointment.confirmed`, `appointment.arrived`, `appointment.cancelled`, `appointment.no_show`, `procedure.completed`, `plan.accepted`, `claim.submitted`, `claim.denied`, `claim.adjudicated`, `lab_case.overdue`, `web_submission.staged`, `task.created`, `task.completed`, `patient.merged`, `inbox_message.received`) together with their minimal JSON Schemas.
2. **Untrusted, non-PHI payloads.** Event payloads carry only opaque IDs, event types, office IDs, non-PHI status/reason codes, dates, and numeric totals—never raw patient names, clinical notes, or message bodies. Consumers MUST treat event payloads as untrusted routing signals and fetch authorized PHI on demand via read tools.
3. **Scoped subscriptions and cursor resumption.**
   - `events/subscribe`, `events/unsubscribe`, `events/list`, `events/poll`, and `events/stream` (SSE push over `POST /mcp`) are bound to the authenticated `api_client`.
   - Callers cannot subscribe to offices outside their `office_id` scope or event categories whose required core permissions they lack.
   - Every delivery carries the monotonic `cursor` and stable ULID `event_id`. Disconnecting and resuming with `after_cursor` replays every committed event strictly in commit order with zero gaps and identical `event_id`s.
4. **Durable webhook delivery.** Subscriptions with `delivery_mode = "webhook"` enqueue `mcp_event_delivery` rows and dispatch asynchronously off the `Store` thread with `X-Prakari-Event-Id` deduplication headers and `X-Prakari-Signature-256` HMAC-SHA256 signatures, exponential backoff up to bounded retry attempts, and explicit `dead_letter` status surfaced in integrations and daily exceptions.
5. **Bounded-approval policy.** Receiving an event NEVER grants authorization to perform a follow-up write. Any downstream action triggered by an event must execute through an explicit authorized tool call (with its own `idempotency_key`, scoped permissions, and audit trail) or stage a draft/approval task for human review.
