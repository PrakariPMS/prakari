# MCP design: Streamable HTTP `/mcp`, workflow tools, and SEP-3415 Events

- Status: Accepted
- Date: 2026-12-02
- Decider: project owner
- Relates to: [ADR 0001](adr/0001-frontend-architecture.md), [ADR 0002](adr/0002-office-deployment.md), [ADR 0005](adr/0005-event-store-access.md), [ADR 0009](adr/0009-day-book-live-updates.md), [ADR 0022](adr/0022-domain-event-log.md), [Permissions](design/permissions.md), [Data model](data-model.md)

Agents and external workflow runtimes that operate on a practice connect to the same `prakari-server` Rust process that owns the SQLite database file. This document defines the Streamable HTTP `/mcp` transport, scoped authentication and audit rules, workflow-oriented tool contracts, error taxonomy, and SEP-3415 MCP Events semantics.

## 1. Transport and deployment shape

1. **Streamable HTTP on the office server.** The `api` crate mounts `POST /mcp` (JSON-RPC 2.0 request/response and streaming notifications) and `GET /mcp/events/stream` (SSE push stream for SEP-3415 subscriptions) on the same router as the office UI.
2. **Single-writer serialization.** Every `/mcp` request dispatches through `Store` (`api/src/store.rs`) onto the one writable `Db` connection (`prakari` crate). The MCP layer never opens SQLite directly and contains no domain business rules. Browser seats, REST `/api/v1` integrations, and `/mcp` clients share one server clock, one transaction helper (`Db::in_transaction`), one idempotency store (`command`), and one audit log (`audit_event`).
3. **Optional thin stdio proxy.** Coding agents or local MCP hosts that require stdio connect through a thin proxy (`prakari-admin mcp-stdio` / `prakari-mcp-stdio`) that forwards JSON-RPC frames over HTTP to `POST /mcp` using a bearer token. The proxy never opens the SQLite file or document share.
4. **Origin boundary.** `/mcp` is authenticated by an explicit bearer credential (`Authorization: Bearer pk_live_...` or `pk_sandbox_...`), not browser cookies, so browser CSRF/origin coupling does not apply.

### Shapes explicitly set aside

- **A separate database-owning MCP process** violates ADR 0002's single-writer rule.
- **Raw SQL or table-shaped CRUD tools** let callers bypass lifecycle transitions, money invariants, existence-leak protections, and transactional audit logging. Every MCP tool wraps an existing core `prakari` read or command.

## 2. Caller identity, RBAC, rate limiting, and audit

1. **Scoped bearer credentials (`api_client`).** Each MCP client authenticates with a bearer token created by a `security.admin` holder (`create_api_client`, stored as SHA-256 hash in `api_client`). Each client carries:
   - `acting_user_id` (`REFERENCES user (id)`): the Practice user identity recorded in `command.user_id` and `audit_event.user_id` (defaults to a dedicated non-human/agent user holding only the permissions needed by the workflow, such as `agent_read_only`).
   - Explicit `scopes` (subset of Prakari's closed 44-permission list in `src/permissions.rs`).
   - Optional `office_id` restriction (when set, requests targeting another office are refused).
   - `rate_limit_per_minute` (enforced before executing tools; exceeded limit answers HTTP `429 Too Many Requests`).
   - `sandbox` flag (`pk_sandbox_*` tokens): read tools succeed normally; mutating tools are refused in sandbox mode (`sandbox_write_blocked`) so agents can dry-run discovery and read flows safely without altering production data.
2. **Effective authority is the intersection.** A tool executes only if **both** (a) the `api_client` token's `scopes` (and optional `office_id`) permit every required permission at the target office, **and** (b) the bound `acting_user_id` passes the core `prakari` permission check inside the domain function. Tool annotations (`readOnlyHint`, `destructiveHint`) are purely advisory metadata; the server never trusts client hints to skip authorization.
3. **Strict `401` vs. `403` split (zero existence leaks).**
   - Missing, malformed, unknown, or revoked bearer tokens fail with HTTP `401 Unauthorized` before any core function or database lookup runs.
   - A valid token that lacks the tool's required scope, targets an unpermitted office, or whose bound acting user lacks the core permission fails with HTTP `403 Forbidden` (or JSON-RPC error `-32003` with `code: "forbidden"` on `tools/call`) before any entity lookup, leaving the database unchanged (aside from the denied audit row and `api_client_log` entry).
   - `tools/list` filters its returned catalog to tools allowed by the caller's scopes and acting user permissions.
4. **Dual audit trail.** Every `/mcp` HTTP call records an operational entry in `api_client_log` (`method`, `path`, `status`, `rate_limited`, `occurred_at`), and every core read or write invoked by a tool writes its standard transactional `audit_event` (and `command` row on writes) inside the core operation's transaction.
5. **Break-glass excluded.** `breakglass.use` is never exposed as an MCP tool; emergency access remains a human-only workflow with documented reason and mandatory review.

## 3. Workflow-oriented tool catalog and rules

All MCP tools follow five invariants:

1. **Workflow-shaped, bounded inputs and outputs.** Tools answer concrete clinical, scheduling, or billing workflows with bounded result sizes and strict JSON Schemas (`additionalProperties: false` / `#[serde(deny_unknown_fields)]`).
2. **ULID identifiers only for writes.** Every mutating tool identifies records by ULIDs returned by read tools; a patient name is never accepted as a write key.
3. **Mandatory `idempotency_key` on every write.** Every mutating tool requires a non-blank `idempotency_key`. Replaying the same key with the same payload returns the stored result with zero duplicate rows; reusing a key with a different payload fails with `idempotency_key_reused`.
4. **PHI minimization.** `get_patient_summary` omits SSN and full insurance member IDs unless the caller holds `phi.export` (and `phi.view_identifiers` where applicable), and honors per-section permissions (`schedule.view`, `chart.view`, `money.view_ledger`).
5. **Single transaction per command.** Each write tool invokes a single core `prakari` command (or atomic core flow) so domain state, `command`, `audit_event`, and `domain_event` commit or roll back together.

### Read tools

| Tool | Core operation | Required permission(s) |
|---|---|---|
| `find_recall_candidates` | `lists::due_recall` | `schedule.view` |
| `find_unscheduled_treatment` | `reports::catalog::run_report("unscheduled_treatment")` | `chart.view` (patient names require `patient.view`) |
| `get_claim_followup_context` | `claims::patient_claims` / `claims::stored_claim` | `claim.view` |
| `get_patient_summary` | `chart_summary::summarize` + `patients::patient_by_id` | `patient.view` (optional sections gated on `schedule.view`, `chart.view`, `money.view_ledger`; identifiers gated on `phi.export`) |
| `calculate_treatment_estimate` | `estimates::patient_estimate` | `chart.view` (`patient.view` for coverage amounts/basis) |
| `find_openings` | `schedule::booking_openings` | `schedule.view` |
| `list_daily_exceptions` | `exceptions::daily_exceptions` | `schedule.view` (per-category permissions applied inside core) |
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
| `prepare_claim_submission` | `claims::stored_claim` + `claims::scrub` (+ optional `claims::attach_claim_documents`) | `claim.prepare` |
| `create_sales_tax_adjustment` | `adjustments::post_patient_adjustment` (charge adjustment) | `money.adjust` (at target `office_id`) |
| `create_discount_plan_adjustment` | `adjustments::post_patient_adjustment` (credit/courtesy adjustment) | `money.adjust` (at target `office_id`) |
| `propose_workflow_rule_version` | `workflows::preview_workflow_rule` + `workflows::create_workflow_rule_draft` / `save_workflow_rule_version` (+ optional `submit_rule_for_approval`); **refuses direct activation** (`mcp_direct_activation_forbidden`) | `setup.office` |

### Error taxonomy

| Condition | HTTP status | JSON-RPC `error.code` | `error.data.code` |
|---|---|---|---|
| Missing / invalid / revoked bearer token | `401` | — (rejected before JSON-RPC) | `unauthorized` |
| Rate limit exceeded | `429` | — | `rate_limited` |
| Malformed JSON / invalid JSON-RPC envelope | `400` | `-32700` / `-32600` | `invalid_request` |
| Unknown JSON-RPC method | `200` | `-32601` | `method_not_found` |
| Unknown tool or schema / unknown-field failure | `200` | `-32602` | `invalid_params` |
| Missing scope, unpermitted office, or acting user denied | `200` | `-32003` | `forbidden` |
| Sandbox token attempting a write tool | `200` | `-32003` | `sandbox_write_blocked` |
| Idempotency key reused with different payload | `200` | `-32009` | `idempotency_key_reused` |
| Domain refusal (conflict, consent blocked, scrub failure, lifecycle) | `200` | `-32010` | specific domain refusal code |

## 4. MCP Events (SEP-3415)

MCP Events exposes Prakari's transactional `domain_event` log ([ADR 0022](adr/0022-domain-event-log.md)) to subscribed workflow runtimes and agents without polling tables.

1. **Discoverable event catalog.** `events/catalog` returns the 16 canonical v1 event types (`appointment.booked`, `appointment.confirmed`, `appointment.arrived`, `appointment.cancelled`, `appointment.no_show`, `procedure.completed`, `plan.accepted`, `claim.submitted`, `claim.denied`, `claim.adjudicated`, `lab_case.overdue`, `web_submission.staged`, `task.created`, `task.completed`, `patient.merged`, `inbox_message.received`) together with their minimal JSON Schemas.
2. **Untrusted, non-PHI payloads.** Event payloads carry only opaque IDs, event types, office IDs, non-PHI status/reason codes, dates, and numeric totals—never raw patient names, clinical notes, or message bodies. Consumers MUST treat event payloads as untrusted routing signals and fetch authorized PHI on demand via read tools.
3. **Scoped subscriptions and cursor resumption.**
   - `events/subscribe`, `events/unsubscribe`, `events/list`, and `events/poll` (plus `GET /mcp/events/stream` for SSE push) are bound to the authenticated `api_client`.
   - Callers cannot subscribe to offices outside their `office_id` scope or event categories whose required core permissions they lack.
   - Every delivery carries the monotonic `cursor` and stable ULID `event_id`. Disconnecting and resuming with `after_cursor` replays every committed event strictly in commit order with zero gaps and identical `event_id`s.
4. **Durable webhook delivery.** Subscriptions with `delivery_mode = "webhook"` enqueue `mcp_event_delivery` rows and dispatch asynchronously off the `Store` thread with `X-Prakari-Event-Id` deduplication headers and `X-Prakari-Signature-256` HMAC-SHA256 signatures, exponential backoff up to bounded retry attempts, and explicit `dead_letter` status surfaced in integrations and daily exceptions.
5. **Bounded-approval policy.** Receiving an event NEVER grants authorization to perform a follow-up write. Any downstream action triggered by an event must execute through an explicit authorized tool call (with its own `idempotency_key`, scoped permissions, and audit trail) or stage a draft/approval task for human review.
