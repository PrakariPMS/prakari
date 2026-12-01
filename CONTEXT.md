# Prakari

Prakari is the practice management system for dental offices. This file defines the domain terms the code and docs use, starting with the chart and the commands that change it.

## Chart

**Chart stream**:
The ordered events for one chart entry, such as a procedure, a finding, a perio exam, a note, or a history entry. A stream is identified by stream type and stream id and numbered by `stream_seq`.

**Chart store**:
The module that owns chart events and the projection rows built from them. It is the only way to append to or read a chart stream. See [ADR 0005](./docs/adr/0005-event-store-access.md).
_Avoid_: chart repo, event repository

**Projection row**:
A row in `finding`, `procedure`, `perio_exam` and similar tables that holds a chart stream's current state. Only the chart store's fold writes it.

**Position**:
The integer that orders chart events across all streams, in write order. It is assigned at append.

## Commands

**Command**:
One user or system action run through the command runner, with idempotency, a permission check, and an audit record. Every write to an event store happens inside a command.

## Time

**Building day**:
The local calendar date in an office's building timezone. Use it for "today" in anything tied to an office.

**Practice day**:
The local calendar date in the practice's timezone. Use it for "today" in practice-wide rules, such as role dates and period close. Decided 2026-11-06.

## Money

**Basis**:
What a shown money figure rests on: `Estimate` (figured from the plan's terms), `From EOB` (what the payer stated), or `Unknown` (no figure, with the reason). A figure with no basis is recorded or posted.
_Avoid_: confidence, certainty.

## Example dialogue

> **Dev:** "When the hygienist finishes a cleaning, which record changes?"
> **Domain expert:** "The procedure's chart stream gets a completed event. The `procedure` row is updated from that event, not written directly."
> **Dev:** "And the order of that event against the others?"
> **Domain expert:** "Its position. That is the write order across every chart stream."
> **Dev:** "Is the office's date or the practice's date used for the completion?"
> **Domain expert:** "The building day, because the completion is tied to the office. Period close uses the practice day."
