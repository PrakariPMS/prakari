# Prakari Interchange Bundle v1

Versioned, PMS-agnostic directory format for migrating practice data into Prakari via `prakari-admin import --db <new-file> --from <bundle-dir>` ([ADR 0019](../../adr/0019-interchange-bundle-and-external-converters.md)).

## Layout

A bundle is a UTF-8 directory containing:

- `manifest.json` (required) — format version (`1`), opaque `source_system` slug, `source_version`, `exported_at` (ISO-8601 UTC), optional practice-wide `cutoff_on` (last legacy ledger date, strictly `< practice_today`), and SHA-256 + row-count checksums for `practice.json` and every present `.jsonl` stream.
- `practice.json` (required) — practice name, IANA `timezone`, `buildings[]` (each with address and IANA `timezone`), and `offices[]` (each referencing a `building_source_id`).
- Optional typed NDJSON (`.jsonl`) streams (one JSON object per line, `additionalProperties: false`, omitted from `manifest.files` when empty):
  1. `procedure_codes.jsonl`
  2. `providers.jsonl`
  3. `operatories.jsonl`
  4. `patients.jsonl`
  5. `responsible_parties.jsonl`
  6. `appointment_types.jsonl`
  7. `availability_rules.jsonl`
  8. `appointments.jsonl`
  9. `completed_procedures.jsonl`
  10. `opening_balances.jsonl`
  11. `historical_claims.jsonl`
  12. `recall_types.jsonl`
  13. `patient_recalls.jsonl`
  14. `exceptions.jsonl`

## Validation guarantees

- Unknown `manifest.files` entries and unlisted regular files in the bundle directory (other than `manifest.json`, `.DS_Store`, and `Thumbs.db`) are refused before `<db>.converting` is created.
- Every `.jsonl` line is validated against its JSON Schema (`*.schema.json`) and serde struct (`#[serde(deny_unknown_fields)]`) in a pre-flight pass before `<db>.converting` is created.
- Cross-row and referential issues (unmapped `source_id`, duplicate keys/names, invalid minutes/intervals, operatory capability mismatches, folded appointment state mismatches, and per-row opening-balance refusals) are written to `<db>.exceptions.tsv` alongside converter-reported rows from `exceptions.jsonl`.
