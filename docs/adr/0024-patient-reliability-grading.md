# ADR 0024: Live-Derived Patient Reliability Grading and Phased Scheduling Controls

- Status: Accepted
- Date: 2026-12-10
- Decider: project owner
- Relates to: [ADR 0008](0008-explicit-lifecycles.md), [ADR 0012](0012-reports-are-live-queries.md), [ADR 0016](0016-offline-clock-skew.md), [ADR 0019](0019-interchange-bundle-and-external-converters.md), [ADR 0022](0022-domain-event-log.md), [Data model](../data-model.md), [Permissions](../design/permissions.md)

## Context

Missed appointments (no-shows and short-notice cancellations) reduce provider and operatory availability while displacing patients who would keep those openings. At the same time, naive "3 strikes" flags stored directly on `patient` rows cause serious operational, fairness, and privacy defects:

1. **Stale / non-auditable scores:** Cached counters drift when events are undone, excused, or age out of the rolling window.
2. **Punishing office-initiated changes or imported legacy history:** Clinic-initiated cancellations or reschedules (`OfficeCancelled`, provider illness, office closures) and legacy visits imported during onboarding (`appointment.source IS NOT NULL`) must never count against a patient.
3. **DST and replacement bugs:** Local wall-clock subtraction miscalculates 24-hour notice across spring-forward and fall-back transitions, and rebooking after a no-show (`replaces_appointment_id IS NOT NULL`) must not erase the no-show from reliability history.
4. **Family unfairness:** When a parent cancels a family's four back-to-back appointments on the same day because a child is ill, counting four separate strikes misrepresents one household incident.
5. **Cross-office and online-booking leakage:** Office-scoped staff must only see reliability history in offices they hold permission to view, and anonymous online booking openings must never vary by visitor history (which would risk leaking PHI/reputation or subtly discriminating before intake).

## Decision

Patient reliability is **live-derived at read/evaluation time** from immutable appointment, event, and excuse records, rolled out in three explicit stages:

### 1. Phased Rollout

- **Phase 1.5 — Prerequisites & Evaluator Foundation (this ADR):**
  1. `appointment.source` tags imported appointments (`source IS NOT NULL`) so onboarding history is excluded from reliability penalties.
  2. `appointment_event.initiator` (`'patient' | 'office'`) on cancellations and reschedules records who initiated a schedule change (`CancelReason::OfficeCancelled` always implies `'office'`).
  3. `appointment_reliability_excuse` is an append-only, immutable (`BEFORE UPDATE` / `BEFORE DELETE` abort triggers) log allowing authorized staff (`schedule.book`) to excuse or un-excuse an individual `cancelled` or `no-show` event with a required non-blank reason and full command/audit history.
  4. `reliability::patient_reliability` evaluates incidents live over a configurable rolling window (default 24 months, configured via `practice_preference` key `"patient_reliability"`).
  5. `reliability::check_booking_guard` sits as **one unified guard hook** inside both `schedule::create_appointment` and `schedule::reschedule` (no separate per-entry-point policy divergence). In Phase 1.5 it returns `Allow`; subsequent phases plug into this single choke point.
- **Reliability v1 — Read-Only Visibility:**
  - Office-scoped factual pill on booking/patient views (`N missed · 24 mo`, hidden from operatory patient-facing displays), reliability columns in `no_shows` and `schedule_utilization`, and soft booking warnings (`BookedAppointment.warnings`). Run in production first to audit false positives before turning on restrictions.
- **Reliability v2 — Opt-in Per-Practice Enforcement:**
  - Practice-configurable prime-time restrictions reusing existing `availability` and `Release` zone logic inside `check_booking_guard`, explicit accommodation and clinical-urgency overrides, staff-side review when accepting `web_staging`/online intake requests, and per-payer deposit policy (disabled by default for Medicaid/program-safety compliance).

### 2. Core Invariants

- **Never stored or cached:** Reliability counts and effective misses are always computed on read from `appointment`, `appointment_event`, `appointment_reliability_excuse`, and the practice's `late_cancel_hours` policy.
- **Imported visits excluded:** Any appointment with `appointment.source IS NOT NULL` is excluded from misses and consecutive kept-visit recovery, and counted separately as `imported_excluded_count`.
- **Office-initiated changes excluded:** Any cancel or reschedule where `initiator = 'office'` or `reason = 'office_cancelled'` is counted as `office_cancel_count` and never penalized.
- **DST-safe UTC notice:** Cancellation lead time is calculated in UTC (`ends_at` / `starts_at` from `starts_local` + `start_utc_offset` vs. `appointment_event.occurred_at`). Only strictly `< late_cancel_hours` hours counts as late.
- **Rebooked no-shows still count:** A `no-show` event (`NOT EXISTS (SELECT 1 FROM appointment_event u WHERE u.undoes_event_id = e.id)`) still counts toward reliability even if the appointment later has `replaces_appointment_id` pointing from a replacement visit.
- **Family-incident deduplication:** Unexcused misses on the same local date (`starts_local` date) sharing the same responsible person (`COALESCE(guarantor_person_id, patient.person_id)`) within the scoped offices collapse into **one household incident** (`max` weight among collapsed misses) instead of multiplying strikes across family members booked the same day.
- **Keep-visit recovery:** Consecutive completed native non-imported visits occurring strictly after the patient's most recent unexcused miss step `effective_misses` down by 1 per `recovery_kept_visits` (default 3, floored at 0) while preserving raw incident history.
- **Office scoping & online privacy:** `patient_reliability` requires `Permission::ScheduleView` and `PatientSight`, restricts queries strictly to `appointment.office_id` held by the reader, and audits each patient read. Anonymous `online_intake::online_booking_openings` never queries or varies by patient reliability.
