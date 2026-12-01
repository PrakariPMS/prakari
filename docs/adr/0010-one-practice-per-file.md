# ADR 0010: One practice per database file

- Status: Accepted
- Date: 2026-11-10
- Decider: project owner
- Related: [ADR 0002](0002-office-deployment.md), [ADR 0003](0003-schema-migrations.md), [ADR 0007](0007-replicas-and-server-takeover.md), PK-217
- Amends: [ADR 0007](0007-replicas-and-server-takeover.md), decisions 8 and 11 (discovery and the epoch check are scoped to one practice)

## Context

Catalogs carry `practice_id`, but users, roles and role assignments belong to the database without a practice key. Practice-day rules need one practice timezone. The family balance sums receivable lines by responsible person over office charts. Allowing several practices in one file would require tenant boundaries throughout identity, authorization, dates and financial reads.

ADR 0003 already specifies one SQLite file per practice for the hosted Pro edition. There is no customer requiring several practices in one file.

## Decision

1. **One practice per database file.** A schema trigger refuses an insert when a practice row already exists, with `one practice per database file` as the error. An empty database remains valid before installation.
2. **Two practices sharing a building run two separate Prakari installs.** Each has its own server PC under ADR 0002 and its own database file, and each file holds its own building and office records. One server PC still runs one Prakari process.
3. **Keep existing `practice_id` columns.** This decision does not change catalog identifiers or remove defensive ownership checks.
4. **Practice-day rules use the practice.** No ordering or choice among practice rows is needed. Single-practice date behavior stays the same.
5. **Edit the schema snapshot in place before release.** No migration is added, following ADR 0003's pre-release policy.

## Alternatives considered

- **A real tenant boundary within one file.** Add practice ownership to users, roles and assignments, scope every financial query, and define tenant selection for every operation. Rejected: a much larger change with no customer requiring it.

## Consequences

- The schema refuses a second practice even when SQL bypasses business operations.
- Users and roles belong to the practice by belonging to its database. Practice-wide date rules have one timezone.
- The family-balance query is correctly scoped: every office chart in the file belongs to the practice. Its existing `practice_id` filter remains.
- Several offices and buildings of the same practice can still share a file.
- Cross-practice data isolation is a file boundary. A building shared by practices is represented separately in their files.
- Two installs can share one office network, so ADR 0007's discovery and takeover rules carry the practice. The announced name and service record include the practice id instead of a bare `prakari.local` (decision 8). The epoch check in decision 11 compares only announcements for the same practice, so one practice's server never refuses to start because of the other's. ADR 0007 is still proposed and neither rule is built; they are built this way. Seat addressing moves to the per-office hostname in PK-298 in any case.
