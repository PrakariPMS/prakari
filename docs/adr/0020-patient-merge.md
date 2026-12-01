# ADR 0020: Controlled patient merge without losing historical attribution

- Status: Accepted
- Date: 2026-12-01
- Decider: project owner
- Relates to: [ADR 0005](0005-event-store-access.md), [ADR 0008](0008-explicit-lifecycles.md), [ADR 0010](0010-one-practice-per-file.md), [ADR 0012](0012-reports-are-live-queries.md), [ADR 0013](0013-one-claim-per-coverage.md), [ADR 0016](0016-offline-clock-skew.md), [Data model](../data-model.md), [Permissions](../design/permissions.md)

*(Numbered 0020 because ADR 0018 and ADR 0019 were accepted before this slice landed.)*

## Context

Duplicate `patient` records enter a practice through legacy migrations, web intake staging, or front-desk duplicate-override registrations. Today `src/registration.rs` warns on probable duplicates at intake and records `duplicate_override_reason`, but once two duplicate `patient` rows exist there is no safe way to consolidate them.

In `schema/prakari/schema.sql`, clinical and financial history is protected by `BEFORE UPDATE` and `BEFORE DELETE` immutability triggers (`chart_event`, `journal_entry`, `journal_line`, `recall_contact`, `patient_marketing_consent_event`, `messaging_consent`, `audit_event`, `audit_change`, `report_export`, `patient_adjustment`, `medical_history_acknowledgment`, `good_faith_estimate`, `coverage_verification`, `coverage_document`, `benefit_accumulator_adjustment`, `estimate`, `predetermination`, `predetermination_request`, `predetermination_override`, `form_signature`, `lab_case_contact`, `prescription`, `prescription_annotation`, `imported_claim`, `recoupment`, `payment_plan_installment`, `document_identity_never_changes`), and `chart` enforces `UNIQUE (patient_id) WHERE role = 'office'` (`chart_one_office_role`).

A merge must never rewrite immutable PHI, clinical event hash chains, document paths/checksums, or posted ledger lines, and must never lose attribution to the patient or person record on which an event originally occurred.

## Decision

### 1. Patient record lifecycle and append-only `patient_merge` log

- Extend `patient.record_state` to `('active', 'entered_in_error', 'merged')`, governed by a `no_std` lifecycle machine in `crates/rules/src/patient_record_lifecycle.rs` (`PatientRecordState`, `PatientRecordEvent::Merge`, `PatientMergeCtx`, `transition`, `allowed_actions`) and registered in `docs/lifecycles.tsv`.
- Add `patient.merged_into_patient_id TEXT REFERENCES patient (id)` with:
  - `CHECK ((record_state = 'merged') = (merged_into_patient_id IS NOT NULL))`
  - `CHECK (merged_into_patient_id IS NULL OR merged_into_patient_id <> id)` (prevents self-merge)
  - Partial FK index `patient_merged_into ON patient (merged_into_patient_id) WHERE merged_into_patient_id IS NOT NULL`
  - `BEFORE UPDATE` trigger `patient_merged_is_terminal` refusing any update that transitions `record_state` away from `'merged'`
  - `BEFORE UPDATE` trigger `patient_merged_target_must_be_active` refusing any `merged_into_patient_id` pointing at a patient whose `record_state <> 'active'`
- Add append-only `patient_merge` (`STRICT, WITHOUT ROWID`):
  - `id TEXT PRIMARY KEY` (ULID)
  - `position INTEGER NOT NULL UNIQUE CHECK (position >= 1)`
  - `source_patient_id TEXT NOT NULL UNIQUE REFERENCES patient (id)` (enforces no double-merge of an already-merged source)
  - `target_patient_id TEXT NOT NULL REFERENCES patient (id)`
  - `reason TEXT NOT NULL CHECK (trim(reason) <> '' AND reason = trim(reason))`
  - `merged_at TEXT NOT NULL CHECK (merged_at <> '')` (server UTC instant)
  - `command_id TEXT NOT NULL REFERENCES command (id)`
  - `CHECK (source_patient_id <> target_patient_id)` (prevents self-merge)
  - Indexes `patient_merge_target (target_patient_id)` and `patient_merge_command (command_id)` (plus the unique index on `source_patient_id`)
  - `BEFORE UPDATE` (`patient_merge_no_update`) and `BEFORE DELETE` (`patient_merge_no_delete`) triggers aborting with `'patient merge is immutable'`
  - `BEFORE INSERT` trigger `patient_merge_target_active` verifying the target patient is `'active'` and the source patient is not `'entered_in_error'`

### 2. Chain flattening without mutating merge history

If patient `A` was merged into `B` (`patient_merge: A -> B`, `A.merged_into_patient_id = B`) and later `B` is merged into `C`:

1. `merge_patients` appends `B -> C` to `patient_merge` (keeping the earlier `A -> B` row untouched, preserving the exact historical merge chain).
2. In the same transaction, before updating `B` to `record_state = 'merged'`, `merge_patients` flattens every prior `patient` row where `merged_into_patient_id = B` to `merged_into_patient_id = C` (keeping `record_state = 'merged'`), then sets `B.record_state = 'merged'` and `B.merged_into_patient_id = C`.
3. Every chart owned by `B` (including `B`'s office chart converted to `'merged'`, plus any `'imported'` or prior `'merged'` charts from `A`) is attached to `C`.
4. Direct lookups of `A` or `B` redirect in one hop to `C`, and survivor reads locate all merged source patients in one indexed lookup (`WHERE merged_into_patient_id = ?1`).

### 3. Immutability-safe chart handling (`role = 'merged'`)

- Extend `chart.role` to `('office', 'imported', 'merged')`. `CHECK ((role = 'imported') = (name IS NOT NULL))` and `UNIQUE INDEX chart_one_office_role ON chart (patient_id) WHERE role = 'office'` stay intact.
- On merge, the source patient's `'office'` chart is updated in place to `role = 'merged'` and `patient_id = target_patient_id`. Any existing `'imported'` or `'merged'` charts belonging to the source patient also move to `patient_id = target_patient_id` with their `role` unchanged.
- A `'merged'` chart is **read-only for new clinical, document, form, and coverage creation**: new procedures, findings, notes, perio exams, treatment plans, documents, forms, and coverages on the survivor always write to the survivor's single `'office'` chart.
- Existing `chart_event` rows, `document` rows (including `relative_path`, `checksum`, and `chart.document_folder` on disk), `journal_line` rows, and projections stay on their original `chart_id` with zero rewrites. Existing open claims on a merged chart remain reachable through the survivor's claims view so in-flight adjudication and EOB posting can conclude cleanly without stranding AR.

### 4. Permission gate (`patient.merge`)

- Add a dedicated practice-wide permission `patient.merge` (`Permission::PatientMerge`, `is_practice_wide() == true`), bringing the closed list to 44 permissions across `src/permissions.rs`, `schema/prakari/schema.sql` (`audit_event`, `role_permission`, `user_override`), `docs/design/permissions.md`, `ui/src/lib/shellState.ts`, and `ui/src/lib/menu/roleTemplates.ts`.
- Ship `patient.merge` on **Owner (`own`)** and **Office manager (`om`)** templates only. Front desk, billing, clinicians, and read-only roles do not hold it by default.
- `preview_patient_merge` requires practice-wide `patient.merge` and `patient.view` (checked before any lookup, zero existence leaks, read-audited for both patients when both exist).
- `merge_patients` requires practice-wide `patient.merge` (checked before any lookup, zero existence leaks), runs as a single audited idempotent command, and records audit attribution for both source and target patients.

### 5. Refusal rules and period locks

`merge_patients` validates in this order after the permission check:

1. Blank or whitespace-only `reason` -> refused (`ReasonRequired`).
2. Unknown `source_patient_id` or unknown `target_patient_id` -> refused (`UnknownPatient`).
3. `source_patient_id == target_patient_id` -> refused (`CannotMergeIntoSelf`, via `patient_record_lifecycle::transition`).
4. Source or target `record_state` fails `patient_record_lifecycle::transition`:
   - source `'merged'` -> `SourceAlreadyMerged`
   - source `'entered_in_error'` -> `SourceNotActive`
   - target `'merged'` -> `TargetAlreadyMerged`
   - target `'entered_in_error'` -> `TargetNotActive`
5. Blocking scheduling conflicts:
   - Any unreleased `resource_reservation` (`role = 'patient'`, `released_at IS NULL`) of the source overlaps in `[starts_at, ends_at)` with an unreleased `patient` reservation of the target -> refused (`OverlappingAppointments`).
   - Any future `scheduled` appointment on the source chart has an attached `lab_case` (`lab_case.appointment_id` or `try_in_appointment_id`) -> refused (`FutureLabCaseAppointment`), because `appointment_chart_stays_the_lab_case_chart` forbids moving that appointment's `chart_id` to the survivor's office chart.
6. **Closed financial periods do not block merges.** `merge_patients` posts zero `journal_entry` and zero `journal_line` rows; historical accounting entries in closed periods are untouched, and pre-merge vs. post-merge balances across the survivor and merged records sum identically to the cent.

### 6. Reversibility policy

Patient merges are **irreversible** and are not undoable through `undo`. Once `merge_patients` commits, `patient.record_state = 'merged'` is terminal (`patient_merged_is_terminal`) and `patient_merge` is append-only. Because a merge re-homes future visits, reservations, waitlist entries, recall settings, external identifiers, and responsible-party links while combining longitudinal reads, a silent rollback after subsequent clinical or financial activity would risk corrupting chart streams and ledger attribution. Mistake prevention relies on the practice-wide `patient.merge` gate, the mandatory side-by-side preview showing both records and blocking conflicts, and the required audit reason. Recovering from an erroneous merge is handled out-of-band (restoring from a pre-merge snapshot per ADR 0004 or creating a corrective record with full administrative audit).

### 7. Complete table-by-table resolution rules

Every table in `schema/prakari/schema.sql` referencing `patient (id)`, `person (id)`, or `chart (id)` (plus polymorphic `external_identifier` and `integration_sync_record`, and indirect child `benefit_accumulator_adjustment`) has an explicit merge rule below:

| Table | Reference(s) | Merge action | Post-merge read / attribution rule |
|---|---|---|---|
| `person` | (root) | Keep both `person` rows unchanged; survivor `person` is authoritative for demographics. | Source `person` remains valid for historical `responsible_party`, `receipt`, `journal_line`, `coverage.subscriber_person_id`, `messaging_consent`, and signer FKs. |
| `contact_point` | `person_id -> person` | Keep source rows intact; copy any active (`effective_to IS NULL`) source `(kind, value, use)` not already active on target `person_id` to target under the merge `command_id`. | Target person holds combined active contact points; historical source contact points retain original attribution. |
| `messaging_consent` | `person_id -> person` | Immutable (`no_update`/`no_delete`); never modified. | Consent checks evaluate latest row per `(channel, purpose)` across survivor `person_id` and merged source `person_id`s, with revocation winning on conflict so an opt-out on either duplicate is never lost. |
| `patient` | `person_id -> person`, `merged_into_patient_id -> patient` | Flatten any prior `merged_into_patient_id = source` to `target`; set source `record_state = 'merged'`, `merged_into_patient_id = target`. | Search, recall, waitlist, and day book exclude `record_state <> 'active'`; direct lookup of source returns `merged_into_patient_id` redirect to survivor. |
| `patient_merge` | `source_patient_id -> patient`, `target_patient_id -> patient` | Insert one immutable row `(id, position, source, target, reason, merged_at, command_id)`. | Permanent merge lineage and attribution record. |
| `chart` | `patient_id -> patient` | Convert source `'office'` chart to `role = 'merged'`, `patient_id = target`; move any source `'imported'` or `'merged'` charts to `patient_id = target` keeping `role`. | Survivor has one `'office'` chart plus all linked `'merged'`/`'imported'` charts; combined reads traverse all charts where `patient_id = target`. |
| `responsible_party` | `patient_id -> patient`, `person_id -> person` | Source's own rows (`patient_id = source`) stay intact. For any OTHER active patient whose open row (`effective_to IS NULL`) points to `person_id = source_person_id`, transition that open row to `target_person_id` (closing at practice today and opening a new row when `effective_from < today`, or updating `person_id` in place when `effective_from >= today`). | Dependents of the duplicate person automatically bill under the surviving person; historical effective intervals remain intact. |
| `appointment` | `chart_id -> chart` | Re-home future `scheduled` appointments on source's office chart (checked to have no linked `lab_case` and no source-chart `good_faith_estimate` / `predetermination_override` / `appointment_plan_item`) to `target_office_chart_id`. Historical (`completed`, `cancelled`, `no-show`) and any non-re-homable appointments remain on the source `'merged'` chart (now owned by `target`). | Day book, patient next-visit, and visit history join `chart.patient_id = target`, showing all past and future visits under the survivor. |
| `resource_reservation` | `patient_id -> patient` | Update unreleased (`released_at IS NULL`) `patient` reservations from `source` to `target` (pre-checked for overlap). Keep released historical reservations untouched on `source`. | Overlap protection applies to the surviving patient across all active visits; historical reservations keep original attribution. |
| `waitlist_entry` | `patient_id -> patient`, `chart_id -> chart` | Re-home `status = 'waiting'` rows to `patient_id = target`, `chart_id = target_office_chart_id`. Leave `booked` and `removed` historical rows untouched. | Active waitlist follows the survivor; historical waitlist outcomes keep original attribution. |
| `patient_recall` | `chart_id -> chart` | For active (`disabled = 0`) rows on source's office chart whose `recall_type_id` is absent on target's office chart, re-home `chart_id = target_office_chart_id`. Leave conflicting or disabled rows on the `'merged'` chart (target's settings win). | Multi-type recall due queries evaluate target's office chart and trigger procedures across all of target's charts (`office` + `merged`). |
| `patient_communication_preference` | `patient_id -> patient` | Leave source row intact; if target has no preference row and source does, insert a copy for target under the merge `command_id`. | Target's explicit preference wins; if absent, source's preference carries over without losing source attribution. |
| `external_identifier` | polymorphic (`target_id`) | Update rows where `target_id = source_patient_id` (patient/chart-number identifiers) to `target_id = target_patient_id` (and `source_person_id` -> `target_person_id` for person entity types). `UNIQUE (source, entity_type, raw_value)` never collides. | Searching by either duplicate's chart number or legacy ID resolves directly to the survivor. |
| `chart_event` | `chart_id -> chart` | Immutable (`no_update`/`no_delete`); untouched. | Hash chains stay valid; combined chart reads query all charts owned by survivor and preserve original `chart_id` / `user_id` / `command_id`. |
| `procedure` | `chart_id -> chart` | Untouched on original `chart_id`. | Combined chart, recall trigger, claims, and production views read across survivor's `office` and `merged` charts. |
| `finding` | `chart_id -> chart` | Untouched on original `chart_id`. | Combined chart reads include findings from merged charts with original attribution. |
| `allergy`, `medication`, `problem`, `risk_flag`, `vital_sign` | `chart_id -> chart` | Untouched on original `chart_id`. | Combined medical history reads include entries from merged charts with original attribution. |
| `medical_history_acknowledgment` | `chart_id -> chart`, `patient_id -> patient`, `signer_person_id -> person` | Immutable (`no_update`/`no_delete`); untouched. | Combined history reads include acknowledgments across `{target} ∪ merged_sources(target)`. |
| `note` | `chart_id -> chart` | Untouched on original `chart_id`. | Combined notes reads surface signed and draft notes from merged charts with original attribution. |
| `treatment_plan` | `chart_id -> chart` | Untouched on original `chart_id`. | Historical plan versions stay readable via merged charts; new plans write to survivor's `office` chart. |
| `perio_exam`, `perio_srp_decision` | `chart_id -> chart` | Untouched on original `chart_id`. | Combined perio exam list and comparison include exams from merged charts with original attribution. |
| `document` | `chart_id -> chart` | Immutable identity (`document_identity_never_changes`); untouched; files stay in original `chart.document_folder`. | Combined document reads traverse all charts owned by survivor and verify each document against its own `chart.document_folder`. |
| `form_signature` | `patient_id -> patient`, `signer_person_id -> person` | Immutable (`no_update`/`no_delete`); untouched. | `patient_forms` evaluates latest rows across `{target} ∪ merged_sources(target)` while preserving original `patient_id` and `document_id`. |
| `coverage`, `coverage_verification`, `coverage_document`, `benefit_accumulator_adjustment` | `chart_id -> chart`, `subscriber_person_id -> person`, `coverage_id -> coverage` | Untouched on original `chart_id` (immutable verifications/documents/adjustments; `coverage_office_chart_only_insert` applies only on insert). | Survivor's active coverages come from its `'office'` chart; historical claims/verifications/accumulators on `'merged'` charts remain readable and attributed. |
| `estimate`, `predetermination`, `predetermination_request`, `predetermination_override`, `good_faith_estimate` | `chart_id -> chart` | Immutable (`no_update`/`no_delete`); untouched. | Remain readable under survivor's linked charts with original attribution. |
| `claim` | `chart_id -> chart` | Untouched on original `chart_id`. | Claims views and COB queries read across all charts owned by survivor (`office` + `merged`); historical and open claims retain original attribution. |
| `lab_case` | `chart_id -> chart` | Untouched on original `chart_id` (future scheduled appointments with an attached `lab_case` block merge until resolved). | Historical/received and unlinked lab cases remain visible under survivor's linked charts. |
| `journal_line` | `chart_id -> chart`, `responsible_person_id -> person` | Immutable (`no_update`/`no_delete`); untouched. | Patient ledger, family ledger, family statement, and AR aging include all charts (`office` + `merged`) and merged `person_id`s so balances before and after merge sum identically to the cent. |
| `receipt` | `payer_person_id -> person` | Untouched on original `payer_person_id`. | Family ledger, receipts, and statements resolve merged `person_id`s alongside survivor `person_id`. |
| `patient_adjustment` | `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Ledger and monthly review reports include adjustments across `{target} ∪ merged_sources(target)`. |
| `payment_plan` | `chart_id -> chart`, `responsible_person_id -> person` | Untouched on original `chart_id` and `responsible_person_id` (`payment_plan_no_delete`). | Survivor ledger and family views surface open/historical payment plans across linked charts. |
| `discount_plan_subscription` | `chart_id -> chart` | Untouched on original `chart_id`. | Historical membership records remain readable under survivor's linked charts. |
| `late_cancel_fee`, `appointment_deposit` | `patient_id -> patient` | Untouched on original `patient_id` (linked to original `appointment_id` / `journal_entry_id` / `receipt_id`). | Ledger and deposit queries read across `{target} ∪ merged_sources(target)`. |
| `recall_contact` | `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Combined recall contact history and outreach reports include contacts across `{target} ∪ merged_sources(target)` with original attribution. |
| `patient_marketing_consent_event` | `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Marketing opt-out evaluation checks `{target} ∪ merged_sources(target)` so an opt-out on either duplicate remains enforced. |
| `prescription` | `chart_id -> chart`, `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Prescription list and prescribing audit report preserve original attribution and include merged charts under survivor. |
| `outgoing_referral`, `incoming_referral` | `chart_id -> chart`, `patient_id -> patient` | Untouched on original `chart_id` / `patient_id`. | Survivor referral lists include rows across `{target} ∪ merged_sources(target)` with original attribution. |
| `imported_claim` | `chart_id -> chart`, `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Survivor historical claims reads include merged charts. |
| `audit_event`, `report_export`, `breakglass_use` | `patient_id -> patient` | Immutable (`no_update`/`no_delete`); untouched. | Patient audit trail and record-bundle pulls include events across `{target} ∪ merged_sources(target)` while keeping the original `patient_id` intact on every row. |
| `web_intake_request`, `web_submission` | `patient_id -> patient`, `matched_patient_id -> patient`, `matched_person_id -> person` | Historical staging audit trail; untouched (`web_submission_raw_immutable`). | Stale links to `source_patient_id` resolve cleanly via `patient.merged_into_patient_id`. |
| `integration_sync_record` | polymorphic (`entity_id`) | Untouched on original `entity_id`. | Historical sync attribution preserved; downstream sync follows active survivor. |

## Consequences

- Zero immutable rows are ever updated or deleted during a merge; every SQLite immutability trigger, `chart_event` hash chain, `document` checksum/path, and `journal_line` entry stays intact.
- `patient.record_state` graduates from `not-lifecycle` to an explicit `no_std` lifecycle machine in `crates/rules/src/patient_record_lifecycle.rs`, retiring the `pending:record_state-writer` exemptions in `docs/lifecycles.tsv`.
- Combined reads (`src/patients.rs`, `src/chart_summary.rs`, `src/receipts.rs`, `src/lists.rs`, `src/reports/`) traverse the survivor's charts (`office` + `merged`) and merged source patient IDs without double-counting merged duplicates in active worklists or searches.
- Adding `patient.merge` gives practices an explicit, auditable separation between routine demographic edits (`patient.edit`) and irreversible record consolidation (`patient.merge`).
