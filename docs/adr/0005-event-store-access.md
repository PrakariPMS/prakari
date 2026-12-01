# ADR 0005: Event stores are reached only through their store module, and only inside commands

- Status: Accepted
- Date: 2026-11-06
- Decider: project owner

## Context

The chart is event-sourced. `chart_event` holds the events. Each row has a stream type, a stream id, a `stream_seq`, and a hash chain. Projection rows in `finding`, `procedure`, `perio_exam` and related tables hold the current state of each stream.

Seven modules call `chart_events::append_event`: clinical, notes, history, plans, claims, images, and chart_events itself. The write functions in `clinical.rs` and `clinical_corrections.rs` also UPDATE projection rows by hand. Each state change is therefore expressed twice: once in the write, and once in a replay fold.

Four replay folds exist: `replayed_procedure` and `replayed_finding` in `clinical.rs`, `replayed_exam` in `perio.rs`, `replayed_entry` in `history.rs`, and `replayed_note` in `notes.rs`. The public replay reads are used only by tests.

Event order is decided in five places. Entries at the same instant tie-break on a random ULID tail (FP-145).

Tests insert into `chart_event` and the projection tables with raw SQL. They use this to build states that the commands cannot create.

ADR 0002 makes one server process the only writer. ADR 0003 makes SQLite the only database, with no database abstraction.

## Decision

1. An event store table is reached only through its store module. For the chart, one chart store module owns `chart_event` and the projection rows built from it. No other module reads or writes those tables with SQL.
2. Every write to an event store happens inside a command. The store's append takes a command context. Only the command runner (`commands::run*`) creates that context, so a write outside a command does not compile.
3. Projection rows are maintained by one fold per stream type, inside the store. Appending an event applies it to the row. Callers never write projection rows.
4. Each chart event gets an integer position at append time: one more than the largest existing position. Position defines write order across all streams. This is safe because ADR 0002 makes one process the only writer.
5. Replay reads stay. They use the same fold as the writes, so a check can prove that the rows equal their events.
6. The store module is a concrete module, not a trait. ADR 0003 rules out a second database. A seam with one adapter is only indirection.
7. The same rule applies to the other append-only tables. `journal_entry` and `journal_line` are written only through `journal.rs`. `audit_event` and `command` are written only through `commands.rs`. The journal already meets this rule. This ADR records it.
8. Tests set up state through commands. Raw SQL against an event store is allowed only in tests of the schema's own guarantees, namely the immutability and hash-chain triggers.

## Alternatives considered

- **Derive state on every read.** Rejected. Reads get slower, and reports and lists must be rewritten.
- **Monotonic ULIDs.** Rejected. Order would depend on one process and on a clock that never steps back.
- **Order by command, then by stream_seq.** Rejected. Command ids have the same random tail as the ULIDs.
- **A repository trait with an in-memory adapter.** Rejected. ADR 0003 applies, and in-memory SQLite already serves the tests.
- **Delete the replay reads.** Rejected. This loses the rows-equal-events check and a later audit "as it was" view.

## Consequences

- The chart store module becomes the largest deep module in the chart area.
- `clinical_corrections` stops issuing UPDATEs.
- FP-145 is fixed by position.
- Tests that build impossible states with raw SQL are rewritten or removed.
- The Chart screen phase (FP-134 to FP-141) builds against the store's interface.
- A test fails if a file under `src` outside the chart event store names `chart_event`, or outside `src/chart_events/plan.rs` names a plan table. `src/chart_events/procedure.rs` may name `procedure_plan_item` because it writes it.
