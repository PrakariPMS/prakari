# ADR 0019: PMS-agnostic interchange bundle and external converters

- Status: Accepted
- Date: 2026-12-01
- Decider: project owner
- Amends: [ADR 0002](0002-office-deployment.md) (document share naming), [ADR 0014](0014-layered-crates.md) (workspace returns to three layers; converters live outside this repository)

## Context

Prakari must remain completely independent of every third-party practice management system (PMS). Keeping source-specific converters, schema adapters, or vendor terminology inside the main `prakari` repository couples Prakari's domain code, schema, permissions, UI, and tests to external systems that Prakari does not own.

At the same time, dental offices migrating from an existing system need a reliable, auditable, lossless cutover path that preserves clinical history, appointments, balances, historical claims, and recall schedules without fabricating charges or breaking financial invariants.

## Decision

1. **External converters live in a separate repository with zero dependency on `prakari`.**
   Each legacy-PMS converter is a standalone application outside the `prakari` workspace. It may be written in any language or runtime appropriate to its source system (Rust, Python, Windows ODBC, etc.) and never imports `prakari` crates or touches Prakari's SQLite schema directly.

2. **Versioned, PMS-agnostic interchange bundle (`docs/interchange/v1/`).**
   External converters emit a self-contained directory bundle defined by strict JSON Schemas (`additionalProperties: false`) under `docs/interchange/v1/`:
   - `manifest.json` (`format_version: 1`, lowercase slug `source_system`, `source_version`, `exported_at`, optional `cutoff_on`, and per-file SHA-256 + row counts)
   - `practice.json` (practice name, timezone, buildings, offices)
   - 14 optional typed NDJSON (`.jsonl`) streams: `procedure_codes`, `providers`, `operatories`, `patients`, `responsible_parties`, `appointment_types`, `availability_rules`, `appointments`, `completed_procedures`, `opening_balances`, `historical_claims`, `recall_types`, `patient_recalls`, and converter-side `exceptions`.

3. **Core bundle importer in `prakari` (`src/bundle_import/`) exposed via `prakari-admin import`.**
   - `prakari-admin import --db <new file> --from <bundle folder>` is the single entry point for creating a new Prakari database from a bundle.
   - **Pre-flight validation before staging:** Before `<db>.converting` is created, the importer verifies `--db` does not exist, checks `format_version == 1`, validates `source_system` slug, rejects unknown manifest keys and unlisted regular files (ignoring OS metadata files `.DS_Store` and `Thumbs.db`), verifies every file's SHA-256 checksum and exact row count, validates `cutoff_on < practice_today` in the practice timezone, parses every JSON/NDJSON row with `#[serde(deny_unknown_fields)]`, and validates structural invariants (dates, times, enums, alloy-requires-gold/PFM, disabled recall requires reason).
   - **Audited command execution & atomic publish:** The importer populates `<db>.converting` through audited commands (`install_bundle` as system user while no human user exists, followed by `import_bundle_*` commands gated by practice-wide `import.run`), writes merged converter + importer exceptions to `<db>.exceptions.tsv`, and atomically renames `<db>.converting` to `<db>` on success (removing `<db>.converting` on failure).
   - **Financial and clinical invariants:**
     - `completed_procedures.jsonl` omits `fee_cents`; imported procedures always store `fee_cents = NULL` and create per-service-year `procedurecode_revision` rows, so imported clinical history never appears on the Claims card or Aged Unbilled report.
     - `opening_balances.jsonl` skips `0`, posts positive balances to `accounts_receivable`, posts negative balances to `patient_credit`, and sets `practice.cutover_on = cutoff_on + 1 day` when at least one non-zero balance is posted.
     - Patients unmentioned in `responsible_parties.jsonl` default to self-responsible before opening balances run.
     - `historical_claims.jsonl` imports read-only into `imported_claim`.
     - Appointments fold through `visit_state::transition` and verify declared state matches the folded event stream.
     - Hidden providers and operatories without an explicit `terminated_on` receive the local date of their last active imported reservation (or practice today if none).

4. **Strict separation enforced in CI (`tests/it/no_external_pms.rs`).**
   No external-PMS names, vendor share names, or converter crates may appear in `prakari` source code, tests, UI, scripts, or documentation. `tests/it/no_external_pms.rs` scans the repository on every `cargo test` run and fails if any external-PMS identifier is introduced.

## Alternatives considered

- **External converters depending on a Rust `prakari::conversion` module.** Forces every converter into Rust, keeps a command-runner bypass surface inside `prakari`, and couples converters to internal SQLite schema changes. Rejected.
- **Keeping converters as crates inside `prakari`.** Leaks external-PMS schemas, quirks, and branding into `prakari` itself. Rejected.

## Consequences

- `prakari` stays a 3-layer workspace (`prakari-rules`, `prakari`, `api`) and remains the sole owner of its SQLite schema, command runner, and audit log.
- New legacy-PMS converters can be built independently against `docs/interchange/v1/` with zero changes to `prakari`.
- `prakari-admin import` ships inside the existing server bundle ([ADR 0017](0017-updates-and-workstation-install.md)).
