# ADR 0021: First-class staff tasks for human follow-up ownership (amending ADR 0012)

- Status: Accepted
- Date: 2026-12-02
- Decider: project owner
- Amends: [ADR 0012](0012-reports-are-live-queries.md) (Decision 5)
- Relates to: [ADR 0008](0008-explicit-lifecycles.md), [ADR 0010](0010-one-practice-per-file.md), [ADR 0014](0014-layered-crates.md), [ADR 0020](0020-patient-merge.md), [Data model](../data-model.md), [Permissions](../design/permissions.md)

*(Numbered 0021 because ADR 0019 and ADR 0020 were accepted before this slice landed.)*

## Context

[ADR 0012](0012-reports-are-live-queries.md) established that reports and worklists are live read-time queries behind one `Report` read model, with no task table, no assignment, and no per-row status. That design remains the right fit for **derived queues**—such as unconfirmed appointments, due recall, unscheduled treatment, late lab cases, aging claims, and overdue payment plans—where membership is completely determined by underlying clinical, scheduling, or financial facts and a row disappears automatically when the underlying fact changes.

Derived queues alone cannot express **human follow-up ownership** where staff must coordinate work that no single underlying domain transition captures:

- "Call Delta Dental on denied claim #4412 by Friday"
- "Follow up with patient on crown financing options next Tuesday"
- "Obtain updated medical clearance from Dr. Patel before surgery"

Without a first-class follow-up record, staff cannot assign a follow-up to a specific person or role, set a due date, defer (snooze) a task until a callback date, or record an explicit completion note distinguishing a reminder from resolved work.

## Decision

### 1. Clear boundary between derived worklists and explicit staff tasks

1. **Derived live-query worklists stay pure queries (ADR 0012).** Unconfirmed visits, recall due, unscheduled treatment, open claims, late lab cases, unpaid payment plans, and reactivation stay read-time queries with no generated task rows. A row leaves the worklist when the domain fact changes.
2. **Explicit human follow-ups live in `staff_task` and `staff_task_event`.** A staff task is created explicitly by staff (or, in Track 2, by a deterministic workflow rule or approved MCP tool) whenever follow-up ownership, due-date accountability, snooze, or explicit completion is needed.
3. **Overdue task reporting reuses ADR 0012's `Report` read model.** The `overdue_tasks` report is registered in the standard report catalog (`Worklist` group) and returns the standard `Report` shape with live query evaluation, drill-down, and audited CSV export.

### 2. Schema: `staff_task` projection and append-only `staff_task_event` log

- `staff_task` (`STRICT, WITHOUT ROWID`) holds the current state of each staff task:
  - Identity and scope: `id` (ULID), `practice_id` (`REFERENCES practice (id)`), `office_id` (`REFERENCES office (id)`), nullable `patient_id` (`REFERENCES patient (id)`).
  - Optional linked domain entity: `entity_kind` in `('patient', 'appointment', 'claim', 'treatment_plan', 'lab_case', 'web_submission', 'none')`, nullable `entity_id` (non-blank trimmed when present), enforced by:
    - `CHECK ((entity_kind = 'none') = (entity_id IS NULL))`
    - `CHECK (entity_kind <> 'patient' OR (patient_id IS NOT NULL AND patient_id = entity_id))`
  - Content and priority: non-blank trimmed `title`, nullable non-blank trimmed `notes`, `priority` in `('fyi', 'important', 'urgent')` (default `'important'`).
  - Lifecycle and deferral: `status` in `('open', 'snoozed', 'completed', 'cancelled')` (default `'open'`), nullable `due_on` (`YYYY-MM-DD`), nullable `snoozed_until` (`YYYY-MM-DD`), enforced by `CHECK ((status = 'snoozed') = (snoozed_until IS NOT NULL))`.
  - Ownership: nullable `assigned_user_id` (`REFERENCES user (id)`), nullable `assigned_role_id` (`REFERENCES role (id)`), mutually exclusive via `CHECK (assigned_user_id IS NULL OR assigned_role_id IS NULL)` so a task is assigned to a specific user, assigned to a role, or unassigned.
  - Attribution and completion: `created_by` (`REFERENCES user (id)`), `created_at` (UTC instant), nullable `completed_by` (`REFERENCES user (id)`), nullable `completed_at` (UTC instant), nullable non-blank trimmed `completion_note`, `command_id` (`REFERENCES command (id)`), enforced by:
    - `CHECK ((status = 'completed') = (completed_by IS NOT NULL))`
    - `CHECK ((status = 'completed') = (completed_at IS NOT NULL))`
    - `CHECK (status = 'completed' OR completion_note IS NULL)`
  - Tasks are never hard-deleted (`BEFORE DELETE` trigger `staff_task_no_delete`); cancelling a task transitions it to `'cancelled'` while preserving full history.
  - Every foreign-key child column has an index (`staff_task_practice`, `staff_task_office`, `staff_task_patient`, `staff_task_assigned_user`, `staff_task_assigned_role`, `staff_task_created_by`, `staff_task_completed_by`, `staff_task_command`), plus a composite query index `staff_task_office_status_due (office_id, status, due_on)`.
- `staff_task_event` (`STRICT, WITHOUT ROWID`) is an immutable, append-only log of task creation and every lifecycle mutation:
  - `id` (ULID), `position` (`INTEGER NOT NULL UNIQUE CHECK (position >= 1)`), `task_id` (`REFERENCES staff_task (id)`), `event_type` in `('created', 'assigned', 'snoozed', 'reopened', 'completed', 'cancelled')`, `occurred_at`, `user_id` (`REFERENCES user (id)`), nullable `assigned_user_id` (`REFERENCES user (id)`), nullable `assigned_role_id` (`REFERENCES role (id)`), nullable `snoozed_until` (`YYYY-MM-DD`), nullable non-blank trimmed `note`, `command_id` (`REFERENCES command (id)`).
  - Enforces `CHECK (assigned_user_id IS NULL OR assigned_role_id IS NULL)`, `CHECK ((event_type = 'snoozed') = (snoozed_until IS NOT NULL))`, and `CHECK (event_type <> 'cancelled' OR note IS NOT NULL)`.
  - `BEFORE UPDATE` (`staff_task_event_no_update`) and `BEFORE DELETE` (`staff_task_event_no_delete`) triggers enforce strict append-only immutability.
  - Every foreign-key child column has an index (`staff_task_event_task (task_id, position)`, `staff_task_event_user`, `staff_task_event_assigned_user`, `staff_task_event_assigned_role`, `staff_task_event_command`).

### 3. Explicit `no_std` lifecycle machine (`crates/rules/src/task_lifecycle.rs`)

Per [ADR 0008](0008-explicit-lifecycles.md) and [ADR 0014](0014-layered-crates.md), `staff_task.status` is governed by `prakari_rules::task_lifecycle`:

- States (`TaskState`): `Open` (`open`), `Snoozed` (`snoozed`), `Completed` (`completed`), `Cancelled` (`cancelled`).
- Events (`TaskEvent`): `Assign`, `Snooze`, `Reopen`, `Complete`, `Cancel`.
- Actions (`TaskAction`): `Assign`, `Snooze`, `Reopen`, `Complete`, `Cancel`, derived directly from `transition(state, event).is_ok()` via `allowed_actions(state)`.

| `staff_task.status` | `assign` | `snooze` | `reopen` | `complete` | `cancel` |
|---|---|---|---|---|---|
| `open` | `open` | `snoozed` | refusal: `AlreadyOpen` | `completed` | `cancelled` |
| `snoozed` | `snoozed` | `snoozed` | `open` | `completed` | `cancelled` |
| `completed` | refusal: `AlreadyCompleted` | refusal: `AlreadyCompleted` | `open` | refusal: `AlreadyCompleted` | refusal: `AlreadyCompleted` |
| `cancelled` | refusal: `AlreadyCancelled` | refusal: `AlreadyCancelled` | `open` | refusal: `AlreadyCancelled` | refusal: `AlreadyCancelled` |

- Reopening a `completed` task transitions `status` to `'open'` and clears `completed_by`, `completed_at`, and `completion_note` on the `staff_task` projection while leaving the original `'completed'` event intact in `staff_task_event`.
- A `snoozed` task whose `snoozed_until <= building_day` (office local date) is automatically treated as actionable in active task lists and overdue checks without requiring a background job to mutate stored rows.

### 4. Permissions, patient scoping, and patient merge

- Staff task operations reuse existing closed-list permissions rather than expanding the permission matrix:
  - Reading tasks (`list_tasks`, `get_task`, `overdue_tasks`) requires `schedule.view` at the task's office(s); reading patient-linked tasks (`GET /api/patients/{patient_id}/tasks`, `get_task`, and `list_tasks` with a `patient_id` filter) also requires `patient.view` checked before lookup so unauthorized callers never learn whether a patient or task exists. On `overdue_tasks`, patient names read `Withheld` without `patient.view`.
  - Writing tasks (`create_staff_task`, `assign_staff_task`, `snooze_staff_task`, `reopen_staff_task`, `complete_staff_task`, `cancel_staff_task`) requires `patient.edit` at the task's office (checked at all offices for unknown task IDs before lookup, plus `patient.view` when linking a patient on create) and runs inside one audited, idempotent `Db` command transaction writing both the `staff_task` mutation and its `staff_task_event` row atomically.
- Under [ADR 0020](0020-patient-merge.md), historical `staff_task` rows on a merged source patient stay untouched on their original `patient_id` and surface under the surviving patient's task reads via `patient_merge::merged_patient_ids`.

## Consequences

- Derived worklists remain lightweight, zero-sync live queries; staff never have to manually close an unconfirmed-visit or recall row after the underlying fact resolves.
- Human follow-up tasks gain first-class assignment, priority, due dates, snooze, explicit completion history, and overdue reporting without leaking PHI or breaking immutability invariants.
- Downstream Track 2 features (deterministic workflow rules and MCP tools) can create and act on staff tasks through the same single-transaction, permission-checked commands.
