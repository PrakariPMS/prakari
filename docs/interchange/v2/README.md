# Prakari Interchange Bundle v2

Versioned, PMS-agnostic directory format extending `v1` for migrating complete practice data into Prakari via `prakari-admin import --db <new-file> --from <bundle-dir>` ([ADR 0019](../../adr/0019-interchange-bundle-and-external-converters.md)).

## Layout

A `v2` bundle is a UTF-8 directory containing:

- `manifest.json` (required) — format version (`2`), opaque `source_system` slug, `source_version`, `exported_at` (ISO-8601 UTC), optional practice-wide `cutoff_on` (last legacy ledger date, strictly `< practice_today`), and SHA-256 + row-count checksums for `practice.json` and every present stream.
- `practice.json` (required) — practice name, IANA `timezone`, `buildings[]` (each with address and IANA `timezone`), and `offices[]` (each referencing a `building_source_id`).
- Optional typed NDJSON (`.jsonl`) streams (one JSON object per line, `additionalProperties: false`, omitted from `manifest.files` when empty):
  1. `procedure_codes.jsonl`
  2. `providers.jsonl`
  3. `operatories.jsonl`
  4. `patients.jsonl`
  5. `responsible_parties.jsonl`
  6. `insurance_carriers.jsonl` (`v2`)
  7. `insurance_plans.jsonl` (`v2`)
  8. `patient_coverages.jsonl` (`v2`)
  9. `appointment_types.jsonl`
  10. `availability_rules.jsonl`
  11. `appointments.jsonl`
  12. `completed_procedures.jsonl`
  13. `treatment_plans.jsonl` (`v2`)
  14. `clinical_notes.jsonl` (`v2`)
  15. `perio_exams.jsonl` (`v2`)
  16. `documents.jsonl` (`v2`)
  17. `opening_balances.jsonl`
  18. `historical_ledger_lines.jsonl` (`v2`)
  19. `historical_claims.jsonl`
  20. `recall_types.jsonl`
  21. `patient_recalls.jsonl`
  22. `exceptions.jsonl`
- Optional pre-cutover summary (`v2`):
  - `reconciliation_totals.json` — expected source financial totals (positive AR, patient credit, net AR, open claim billed cents, per-account balances), operational counts, and accounted exception counts verified by `prakari-admin reconcile --db <file> --from <bundle-dir>`.

## Validation guarantees

- `v1` bundles (`format_version: 1`) remain strictly accepted with the original 14 optional streams; `v2`-only streams in a `v1` manifest are refused.
- Unknown `manifest.files` entries and unlisted regular files in the bundle directory (other than `manifest.json`, `.DS_Store`, and `Thumbs.db`) are refused before `<db>.converting` is created.
- Every `.jsonl` line is validated against its JSON Schema (`*.schema.json`) and serde struct (`#[serde(deny_unknown_fields)]`) in a pre-flight pass before `<db>.converting` is created.
- Cross-row and referential issues (unmapped `source_id`, duplicate keys/names, duplicate or overlapping coverage ordinals, invalid intervals, and per-row refusals) are written to `<db>.exceptions.tsv` alongside converter-reported rows from `exceptions.jsonl`.
