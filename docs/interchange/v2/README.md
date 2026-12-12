# Prakari Interchange Bundle v2

Versioned, PMS-agnostic directory format extending `v1` for migrating complete practice data into Prakari via `prakari-admin import --db <new-file> --from <bundle-dir>` ([ADR 0019](../../adr/0019-interchange-bundle-and-external-converters.md)).

## Layout

A `v2` bundle is a UTF-8 directory containing:

- `manifest.json` (required) — format version (`2`), opaque `source_system` slug, `source_version`, `exported_at` (ISO-8601 UTC), optional practice-wide `cutoff_on` (last legacy ledger date, strictly `< practice_today`), and SHA-256 + row-count checksums for `practice.json` and every present stream.
- `practice.json` (required) — practice name, IANA `timezone`, `buildings[]` (each with address and IANA `timezone`), and `offices[]` (each referencing a `building_source_id`).
- Optional typed NDJSON (`.jsonl`) streams (one JSON object per line, `additionalProperties: false`, omitted from `manifest.files` when empty):
  1. `procedure_codes.jsonl`
  2. `fee_schedules.jsonl` (`v2`)
  3. `fees.jsonl` (`v2`)
  4. `providers.jsonl`
  5. `operatories.jsonl`
  6. `patients.jsonl`
  7. `responsible_parties.jsonl`
  8. `insurance_carriers.jsonl` (`v2`)
  9. `insurance_plans.jsonl` (`v2`)
  10. `patient_coverages.jsonl` (`v2`)
  11. `appointment_types.jsonl`
  12. `availability_rules.jsonl`
  13. `appointments.jsonl`
  14. `completed_procedures.jsonl`
  15. `treatment_plans.jsonl` (`v2`)
  16. `clinical_notes.jsonl` (`v2`)
  17. `perio_exams.jsonl` (`v2`)
  18. `documents.jsonl` (`v2`)
  19. `opening_balances.jsonl`
  20. `historical_ledger_lines.jsonl` (`v2`)
  21. `historical_claims.jsonl`
  22. `recall_types.jsonl`
  23. `patient_recalls.jsonl`
  24. `exceptions.jsonl`
- Optional pre-cutover summary (`v2`):
  - `reconciliation_totals.json` — expected source financial totals (positive AR, patient credit, net AR, open claim billed cents, per-account balances), operational counts, and accounted exception counts verified by `prakari-admin reconcile --db <file> --from <bundle-dir>`.

## Validation guarantees

- `v1` bundles (`format_version: 1`) remain strictly accepted with the original 14 optional streams; `v2`-only streams in a `v1` manifest are refused.
- Unknown `manifest.files` entries and unlisted regular files in the bundle directory (other than `manifest.json`, `.DS_Store`, and `Thumbs.db`) are refused before `<db>.converting` is created.
- Every `.jsonl` line is validated against its JSON Schema (`*.schema.json`) and serde struct (`#[serde(deny_unknown_fields)]`) in a pre-flight pass before `<db>.converting` is created.
- Cross-row and referential issues (unmapped `source_id`, duplicate keys/names, duplicate or overlapping coverage ordinals, invalid intervals, and per-row refusals) are written to `<db>.exceptions.tsv` alongside converter-reported rows from `exceptions.jsonl`.
