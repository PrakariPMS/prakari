# ADR 0022: Transactional typed domain event log and cursor stream (amending ADR 0009)

- Status: Accepted
- Date: 2026-12-02
- Decider: project owner
- Amends: [ADR 0009](0009-day-book-live-updates.md) (Decision 2: The signal)
- Relates to: [ADR 0005](0005-event-store-access.md), [ADR 0008](0008-explicit-lifecycles.md), [ADR 0010](0010-one-practice-per-file.md), [ADR 0014](0014-layered-crates.md), [ADR 0020](0020-patient-merge.md), [ADR 0021](0021-staff-tasks.md), [Data model](../data-model.md), [Permissions](../design/permissions.md)

*(Numbered 0022 because ADR 0020 and ADR 0021 were accepted before this slice landed.)*

## Context

[ADR 0009](0009-day-book-live-updates.md) added an outermost-commit signal that bumps one server-wide `version` number whenever a command commits and broadcasts `event: changed {version}` over SSE so browser seats refresh the day book without polling. That coarse server-wide counter works well for browser screen invalidation because the day book simply re-reads its current date and office.

Deterministic practice automation, local event-driven workflows, and MCP Events subscriptions require more than an untyped counter:

- They need **committed business transitions** (for example, `appointment.cancelled` or `claim.denied`) rather than raw table-row change noise.
- They need **monotonic, replayable cursors** and **stable event IDs** (ULIDs) so consumers can resume after restarts and deduplicate deliveries safely.
- They must participate in SQLite **transactions and savepoints** so a refused command or rolled-back multi-command batch never emits phantom events, and an idempotent command replay never emits duplicate events.
- They must respect Prakari's **PHI minimization and RBAC boundaries**: event routing payloads cannot leak patient names, notes, or clinical text, and cursor reads must enforce office scope and audit access.

## Decision

### 1. Canonical v1 dental event catalog

Every row in `domain_event` carries one of 16 canonical v1 event types enforced by a SQL `CHECK` constraint and mirrored by `DomainEventType` in `src/domain_events.rs`:

| `event_type` | `entity_kind` | `entity_id` | Emitting core area | Allowed non-PHI `payload_json` fields |
|---|---|---|---|---|
| `appointment.booked` | `appointment` | `appointment.id` | `src/schedule.rs` | `appointment_type_id`, `operatory_id`, `provider_id`, `starts_at`, `ends_at` |
| `appointment.confirmed` | `appointment` | `appointment.id` | `src/schedule.rs` | `method`, `confirmation` |
| `appointment.arrived` | `appointment` | `appointment.id` | `src/schedule.rs` | `flow` |
| `appointment.cancelled` | `appointment` | `appointment.id` | `src/schedule.rs` | `reason_code`, `status` |
| `appointment.no_show` | `appointment` | `appointment.id` | `src/schedule.rs` | `status` |
| `procedure.completed` | `procedure` | `procedure.id` | `src/clinical.rs` | `chart_id`, `procedure_code_id`, `service_date`, `provider_id`, `appointment_id` |
| `plan.accepted` | `treatment_plan` | `treatment_plan.id` | `src/plans.rs` | `chart_id`, `plan_version_id`, `item_count` |
| `claim.submitted` | `claim` | `claim.id` | `src/claims/` | `chart_id`, `coverage_id`, `billed_cents` |
| `claim.denied` | `claim` | `claim.id` | `src/claims/` | `chart_id`, `coverage_id`, `reason_code` |
| `claim.adjudicated` | `claim` | `claim.id` | `src/claims/` | `chart_id`, `coverage_id`, `paid_cents`, `patient_cents`, `write_off_cents` |
| `lab_case.overdue` | `lab_case` | `lab_case.id` | `src/lab_cases.rs` | `chart_id`, `due_on`, `stage` |
| `web_submission.staged` | `web_submission` | `web_submission.id` | `src/web_staging.rs` | `kind`, `source_channel` |
| `task.created` | `staff_task` | `staff_task.id` | `src/tasks.rs` | `linked_entity_kind`, `linked_entity_id`, `priority`, `due_on`, `assigned_user_id`, `assigned_role_id` |
| `task.completed` | `staff_task` | `staff_task.id` | `src/tasks.rs` | `linked_entity_kind`, `linked_entity_id`, `priority` |
| `patient.merged` | `patient` | surviving `patient.id` | `src/patients.rs` | `source_patient_id`, `surviving_patient_id` |
| `inbox_message.received` | `inbox_message` | `inbox_message.id` | `src/messaging.rs` | `channel`, `kind` |

Adding a new canonical event type is an explicit schema and ADR revision; arbitrary ad-hoc event strings are refused by SQLite.

### 2. Payload minimization and PHI boundary

1. **IDs and non-PHI codes only.** `payload_json` is restricted to a JSON object holding opaque internal IDs, non-PHI enum/status/reason codes, ISO dates/timestamps, and integer counts or cent totals required for deterministic routing and rule matching.
2. **Zero raw PHI or free text.** `payload_json` MUST NOT contain patient names, dates of birth, street addresses, phone numbers, email addresses, free-text clinical notes, appointment notes, cancellation notes, task titles/notes, message bodies, medical alerts, or raw claim/form attachments.
3. **Pull authorized PHI on demand.** Any consumer (workflow rule, MCP client, or integration worker) that needs patient demographics, clinical records, or message text fetches them through the standard permission-checked, audited core read APIs using the `entity_kind`, `entity_id`, `office_id`, and `patient_id` from the event row.
4. **RBAC, office scoping, and read auditing still apply to the stream.** Even an event pairing `patient_id` with `event_type` reveals that a patient had a clinical, scheduling, or billing transition. Reading `domain_event` therefore runs through an audited core read (`domain_events::read_domain_events`) that checks caller permissions, filters rows to the caller's permitted offices (never leaking events from unauthorized offices), and writes per-patient read audit rows for any patient-linked events returned.

### 3. Schema: append-only `domain_event` table

`schema/prakari/schema.sql` adds `domain_event` (`STRICT`, rowid table because SQLite requires rowid for `INTEGER PRIMARY KEY AUTOINCREMENT`):

- `cursor INTEGER PRIMARY KEY AUTOINCREMENT` — strictly monotonic, practice-wide commit-order cursor; never reused across rollbacks or maintenance.
- `event_id TEXT NOT NULL UNIQUE CHECK (event_id <> '')` — stable ULID identifier for downstream deduplication.
- `event_type TEXT NOT NULL CHECK (event_type IN (...))` — one of the 16 canonical v1 event types.
- `entity_kind TEXT NOT NULL CHECK (entity_kind <> '')` — domain entity category (`appointment`, `procedure`, `treatment_plan`, `claim`, `lab_case`, `web_submission`, `staff_task`, `patient`, `inbox_message`).
- `entity_id TEXT NOT NULL CHECK (entity_id <> '')` — opaque ID of the affected entity.
- `office_id TEXT REFERENCES office (id)` — nullable for practice-wide events (for example, `patient.merged` or an unmatched `inbox_message.received`).
- `patient_id TEXT REFERENCES patient (id)` — nullable for non-patient events (for example, a general staff task or an unmatched web submission / inbox message).
- `command_id TEXT NOT NULL REFERENCES command (id)` — links every event to the audited command row written in the same transaction.
- `occurred_at TEXT NOT NULL CHECK (occurred_at <> '')` — UTC instant from the server clock when the command emitted the event.
- `payload_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload_json) AND json_type(payload_json) = 'object')` — minimal non-PHI JSON object.

Indexes cover every query pattern and every foreign-key child column:

- `domain_event_type_cursor ON domain_event (event_type, cursor)`
- `domain_event_office_cursor ON domain_event (office_id, cursor)`
- `domain_event_patient_cursor ON domain_event (patient_id, cursor)`
- `domain_event_command ON domain_event (command_id)`

Triggers `domain_event_no_update` (`BEFORE UPDATE`) and `domain_event_no_delete` (`BEFORE DELETE`) enforce strict append-only immutability during live operation.

### 4. Transactional participation and outermost-commit signaling (amending ADR 0009)

1. **Written inside the command transaction.** Core commands call internal `domain_events::append_domain_event(db, command, event)` inside the same `commands::run` / `commands::run_as` transaction that writes the domain mutation, `command` row, and `audit_event` row.
2. **Savepoint and rollback safety.** If a single command is refused or if a later command inside a multi-command `Db::in_transaction` batch fails, SQLite rolls back the transaction/savepoint and discards every uncommitted `domain_event` row. No phantom event is stored or broadcast.
3. **Idempotent replay safety.** When a command is replayed with an existing `idempotency_key`, `commands::execute` returns the stored result before invoking the command body, writing zero duplicate `domain_event` rows and emitting no signal.
4. **Outermost-commit cursor wakeup.** Extending ADR 0009 Decision 2, after each store job in `api/src/store.rs`, when `committed_commands` advances on outermost commit, the store reads the latest committed `domain_event.cursor` (`COALESCE(MAX(cursor), 0)`) on the store connection before taking the next job and broadcasts both the incremented day-book `version` and the latest committed `cursor`. Existing day-book SSE clients continue consuming `version` unchanged; local event consumers and future MCP Events relays receive immediate wakeup notifications with the committed cursor ceiling and pull authorized rows via `read_domain_events(after_cursor, ...)`. Reads, refused commands, rolled-back transactions, and idempotent replays never advance `committed_commands` and therefore never signal.

### 5. Retention and compaction boundaries

- `domain_event` is an operational transition stream, not the clinical, scheduling, or financial system of record (`chart_event`, `appointment_event`, `journal_entry`, and `audit_event` remain the permanent authoritative logs).
- The live server **never** updates or deletes `domain_event` rows (`domain_event_no_update` and `domain_event_no_delete` stay active at all times).
- If a long-running practice database requires log compaction in a future release, compaction is strictly an explicit offline `prakari-admin` maintenance operation that:
  1. Exports rows older than a configured retention horizon (minimum 90 days) into a sealed, checksummed archive before removing them.
  2. Refuses to prune past the lowest active cursor checkpoint registered by any local automation consumer.
  3. Preserves `sqlite_sequence` for `domain_event` so `cursor` remains strictly monotonic and never reuses an older cursor number.
- Until an explicit retention policy is added, all `domain_event` rows are retained indefinitely; with minimal non-PHI JSON payloads (~250 bytes/row) at ~200–400 events per office day, 6 years of events occupy roughly 100–200 MB per practice.

## Consequences

- Downstream Track 2 features (deterministic automation rules, local webhooks/connectors, and MCP Events subscriptions) have a single transactional, replayable, strictly ordered event stream with stable ULIDs and monotonic cursors.
- Zero phantom events on rollback and zero duplicate events on idempotent replay are guaranteed by SQLite transactions rather than best-effort post-commit hooks.
- Keeping `payload_json` strictly free of raw PHI reduces the blast radius of event routing and keeps full PHI access inside existing audited core read paths.
- Adding a new domain transition to the stream requires updating the schema `CHECK` constraint, `DomainEventType`, and this ADR, keeping the event catalog explicit and versioned.
