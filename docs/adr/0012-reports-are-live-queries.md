# ADR 0012: Reports are live queries behind one read model

- Status: Accepted
- Date: 2026-11-16
- Decider: project owner (through the director, PK-534)

## Context

The core returns four totals from the journal (`src/reports.rs`) and a day sheet, and nothing else. About twenty scenarios need reports, lists and an export. Several say "a task is created".

## Decision

1. A report is a query run at read time. Nothing is stored, scheduled or cached. `generated_at` is the read's instant.
2. Every report returns one shape, `Report`: columns, rows, totals, definitions, period, filters. One route serves all of them (`GET /api/reports/{name}`), one index lists what the caller may open (`GET /api/reports`), and one card shows any of them.
3. A report is one module with a definition in one catalog. The menu is filled from the index. A new report adds no UI code and no route.
4. A figure can be drilled to its lines. The lines come from the same selection as the figure, so their sum equals it. The drill reference is an opaque token; journal line ids never leave the server.
5. A derived worklist is a report in the Worklist group, with no assignment and no per-row status: a row leaves the list automatically when the fact behind it changes. *(Amended by [ADR 0021](0021-staff-tasks.md): explicit human follow-up tasks live in `staff_task` / `staff_task_event` with assignee, due date, snooze, and explicit completion, and their overdue queue plugs into this read model as the `overdue_tasks` report.)*
6. CSV is the same report in another format. Patient columns need `phi.export`. Every CSV read is logged with user, row count and columns in `report_export`, and the log cannot be turned off.
7. Reports are by journal entry date. A closed period does not change, because the journal refuses entries in it.

## Alternatives considered

- **A card and a route per report.** About 25 edits to `App.svelte` and `app.rs`. Rejected.
- **A task table with assignment for every worklist.** Machinery that derived worklists do not need; `docs/implementation.md` already says each derived list is a query. Rejected for derived queues (amended by [ADR 0021](0021-staff-tasks.md) for explicit human follow-up tasks).
- **Stored snapshots for "the same number twice".** The journal is immutable and periods lock, so a live query already repeats. Rejected.

## Consequences

- A slow report is slow on every read. Accepted until one is measured to be a problem.
- Derived role queues remain live queries visible to holders of a permission, while explicit human follow-ups with assignee, due date, snooze, and completion live in `staff_task` / `staff_task_event` ([ADR 0021](0021-staff-tasks.md)).
- The report shape is an API. Adding a field is cheap; changing a cell's meaning is not.

## Amendment 2026-12-02: Explicit staff tasks for human follow-up ownership

- Date: 2026-12-02
- Decider: project owner (PK-827a)
- Superseded / narrowed point: Decision 5 ("no task table, no assignment and no status on a row").

Derived worklists (unconfirmed appointments, recall due, unscheduled treatment, late lab cases, aging claims, overdue payment plans, reactivation) remain pure read-time live queries under ADR 0012. Human follow-up tasks that require explicit assignment (`assigned_user_id` or `assigned_role_id`), priority, due dates, snooze deferral, and explicit completion are modelled by `staff_task` and append-only `staff_task_event` under [ADR 0021](0021-staff-tasks.md). Their overdue queue (`overdue_tasks`) is exposed as a Worklist report in the standard ADR 0012 `Report` read model.
