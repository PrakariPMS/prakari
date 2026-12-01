# ADR 0003: SQLite-only schema migrations

- Status: Accepted
- Date: 2026-11-06
- Decider: project owner
- Amended by: [ADR 0017](0017-updates-and-workstation-install.md) (decision 5: pre-migration backup written to `.tmp`, `fsync`ed, and atomically renamed)

## Context

Today there are no migrations. `src/db.rs` embeds `schema/prakari/schema.sql` with `include_str!` and runs it once, when a database is created (`install_prakari_schema`). Schema changes during development are handled by recreating the database file. That stops working once an office keeps its live data in Prakari.

The schema is SQLite-specific. It has 70 STRICT tables, 47 WITHOUT ROWID tables, and 23 triggers that enforce rules with `RAISE`. The core issues SQL through rusqlite directly: about 364 call sites, `?1` placeholders, `json_extract`, `date()`, and `datetime()`.

`docs/data-model.md` (Out of scope) already excludes a Postgres row-level-security scheme. ADR 0001 makes the core the only code that touches SQLite. ADR 0002 makes the server process the only owner of the file.

## Decision

1. **SQLite only.** No Postgres support and no database abstraction layer. Revisit only if a paying customer contractually requires another database. Keeping all SQL in the core crate keeps such a port contained.
2. **Migrations are numbered steps compiled into the binary.** The schema version is `PRAGMA user_version`. No new dependency.
3. **A step is either SQL or a Rust function** (for data rewrites). Each step runs in its own transaction and sets `user_version` in that transaction.
4. **The server runs pending migrations at startup,** before it accepts HTTP requests.
5. **Before the first pending step, the server copies the database** with the SQLite online backup API (rusqlite `backup` feature, already enabled) to `<db file>.pre-v<N>`.
6. **Forward only.** There are no down migrations. Rolling back means restoring that copy.
7. **A database whose `user_version` is newer than the binary's latest step is refused at startup.** This covers an old binary opening a new database.
8. **`prakari-admin` refuses to run when the database version does not match its binary.** It never migrates.
9. **A step that rebuilds a table** (SQLite's 12-step ALTER procedure) turns `foreign_keys` off outside the transaction, runs `PRAGMA foreign_key_check` before commit, and turns it back on. After all steps, the existing balanced-journal check runs.
10. **`schema/prakari/schema.sql` remains the snapshot of the current schema,** and it is what a new database is created from. A test checks that applying every migration to the first released schema produces the same schema as `schema.sql`. A second test migrates a stored fixture database from every released version.

## Alternatives considered

- **Postgres and SQLite both** (for example sqlx with a migrations folder per database). This means two copies of every migration and every trigger, an async rewrite of all call sites, and the test suite run twice. Rejected.
- **An ORM migration language** (SeaORM, Diesel, refinery). These cannot express STRICT, WITHOUT ROWID, or the `RAISE` triggers, so steps fall back to raw SQL anyway. Rejected.
- **A migration crate such as rusqlite_migration.** It does roughly what decision 2 describes, but the code needed is small enough to own. Rejected for now.

## Consequences

- Upgrading the server can change the database. The pre-migration copy is the rollback.
- The server and `prakari-admin` must ship together at the same version.
- The hosted multi-building service (Pro) also runs on SQLite, one file per practice. Its backup and replication design is a separate ADR.
- Until the first release that real data lives in, re-conversion remains acceptable in development. The first migration step is numbered from that release's schema.
