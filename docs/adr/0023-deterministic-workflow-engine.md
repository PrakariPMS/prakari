# ADR 0023: Deterministic Workflow and Rules Engine

- **Status:** Accepted
- **Date:** 2026-12-02
- **Related:** [ADR 0004](0004-command-boundary.md), [ADR 0005](0005-permissions-and-audit.md), [ADR 0008](0008-lifecycles.md), [ADR 0021](0021-staff-tasks.md), [ADR 0022](0022-domain-event-log.md)

## Context

Dental offices rely on repeatable, clinic-specific automations: alerting clinical staff at check-in when a patient has an unacknowledged premedication flag, creating follow-up tasks when accepted treatment remains unscheduled, queuing recall outreach when a patient becomes due, or flagging aged insurance claims for billing follow-up.

Arbitrary embedded scripts or unconstrained autonomous agents are unsafe inside a clinical and financial system of record:

1. Scripts are difficult for office managers to audit, preview, or share safely across practices.
2. Unbounded automations can double-send patient communications, loop infinitely across chained triggers, or execute stale delayed steps after a patient has already booked.
3. Rolling back an automation rule must never silently rewrite or delete already-posted clinical records, journal entries, or sent messages.

## Decision

### 1. Declarative rule structure (no arbitrary scripts)

Every workflow rule consists of a mutable metadata header (`workflow_rule`) pointing to immutable version snapshots (`workflow_rule_version`). Each version stores three validated JSON documents:

- **Trigger (`trigger_kind`, `trigger_json`)**:
  - `domain_event`: subscribes to one or more canonical event types from `domain_event` (ADR 0022).
  - `schedule`: evaluates a bounded time-elapsed dental cohort query (for example `unscheduled_accepted_plan`, `aged_open_claim`, `due_recall`, `overdue_lab_case`, `unconfirmed_visit`) with an explicit threshold in days or hours.
- **Grouped criteria AST (`criteria_json`)**:
  - Recursive boolean combinators `all` (AND), `any` (OR), and `none` (NOT) over whitelisted typed fields.
  - Leaf predicates support `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `in`, `contains`, `is_missing`, and `is_present`, with explicit handling of missing/null values so null fields never silently pass numeric or text comparisons.
  - Every evaluation produces a structured `EvaluationTrace` recording every field value inspected and whether each predicate matched or failed.
- **Typed, permission-aware actions (`actions_json`)**:
  - `in_app_alert`: writes a deterministic `workflow_in_app_alert` banner surfaced immediately on DayBook check-in and the patient chart, with explicit staff acknowledgment tracking and zero external/LLM latency.
  - `create_staff_task`: calls `tasks::create_staff_task` (ADR 0021) with rule attribution and deterministic idempotency key.
  - `queue_patient_message`: queues a patient outreach message via the messaging command boundary, honoring `patient_communication_preference`, `outreach_stop`, and marketing opt-out rules.
  - `generate_document`: renders a templated document payload for review/filing without mutating clinical history.
  - `propose_record_write`: stages a bounded record-write proposal in `workflow_approval` for explicit human review (`approve` or `reject`); no rule executes arbitrary clinical or ledger mutations directly without human approval.

### 2. Explicit lifecycles (ADR 0008)

All five stateful workflow columns are governed by `no_std` state machines in `crates/rules/`:

- `workflow_rule.status` (`workflow_rule_lifecycle.rs`): `draft`, `pending_approval`, `active`, `paused`, `archived`.
- `workflow_run.status` (`workflow_run_lifecycle.rs`): `pending`, `running`, `waiting_delay`, `awaiting_approval`, `completed`, `skipped`, `failed`, `cancelled`.
- `workflow_step.status` (`workflow_run_lifecycle.rs`): `pending`, `completed`, `skipped`, `failed`, `cancelled`.
- `workflow_approval.status` (`workflow_run_lifecycle.rs`): `pending`, `approved`, `rejected`, `expired`.
- `workflow_in_app_alert.status` (`workflow_run_lifecycle.rs`): `active`, `acknowledged`, `dismissed`.

### 3. Safety guards and explainability

- **Idempotency and deduplication**: `workflow_run` enforces `UNIQUE (rule_version_id, dedupe_key)` and `workflow_step` enforces `UNIQUE (idempotency_key)` so replaying a `domain_event` or retrying a failed step never duplicates a task, message, or alert.
- **Debounce**: `workflow_rule.debounce_seconds` suppresses repeated runs for the same entity within the configured cooldown window.
- **Recursion guard**: every run tracks `recursion_depth` and rejects execution when `recursion_depth >= workflow_rule.max_recursion_depth` or when a rule cycle is detected, recording an explicit `failed` trace rather than looping.
- **Live eligibility re-check**: before any delayed step (`waiting_delay`) executes, the runner re-evaluates the rule's criteria against current live database state; if the patient no longer matches (for example, booked an appointment mid-sequence), the step and run transition cleanly to `skipped` with the exact re-check trace recorded.
- **Bounded retries and exception surfacing**: failed steps retry up to `max_attempts`; exhausted failures transition the run to `failed` and surface in `daily_exceptions`.
- **Global and per-rule pause**: `workflow_setting.global_paused` immediately halts all rule evaluations practice-wide; individual rules can also be paused or rolled back to any prior immutable `workflow_rule_version`.
- **Config rollback vs. record correction**: rolling back `workflow_rule.active_version_number` changes future evaluations only. Already-posted clinical facts, staff tasks, alerts, or financial journal entries remain immutable and are corrected solely through their standard auditable commands.

### 4. Read-only dry-run preview and portable rule packs

- **Dry-run preview** executes trigger cohort loading, criteria evaluation, and action planning in strict read-only mode, returning matched count, sample entities, and rendered proposed actions while writing zero rows to `command`, `workflow_run`, `staff_task`, or `outbox_message`.
- **Portable rule packs** (`prakari.rule_pack/v1`) serialize workflow rules, saved worklists, and message/document templates as versioned JSON with dependency validation (checking referenced recall types, procedure codes, and templates) and conflict warnings. Imported packs always land in `draft` state and never auto-activate.

## Consequences

- Office managers get full transparency from triggering event to evaluated criteria to resulting action or skip reason.
- Every side effect remains inside Prakari's command, permission, and audit boundary.
- External agents authoring rules over MCP can only draft, validate, preview, and stage rules for human approval (`pending_approval`), preserving human-in-the-loop governance.
