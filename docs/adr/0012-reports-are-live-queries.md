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
5. A worklist is a report in the Worklist group. There is no task table, no assignment and no status on a row. A row leaves the list when the fact behind it changes.
6. CSV is the same report in another format. Patient columns need `phi.export`. Every CSV read is logged with user, row count and columns in `report_export`, and the log cannot be turned off.
7. Reports are by journal entry date. A closed period does not change, because the journal refuses entries in it.

## Alternatives considered

- **A card and a route per report.** About 25 edits to `App.svelte` and `app.rs`. Rejected.
- **A task table with assignment.** Machinery no other feature needs; `docs/implementation.md` already says each list is a query. Rejected.
- **Stored snapshots for "the same number twice".** The journal is immutable and periods lock, so a live query already repeats. Rejected.

## Consequences

- A slow report is slow on every read. Accepted until one is measured to be a problem.
- "A task assigned to a role" is met as a list visible to the holders of a permission.
- The report shape is an API. Adding a field is cheap; changing a cell's meaning is not.
