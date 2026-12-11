use prakari::db::{Clock, Db};
use rusqlite::types::Value;

#[derive(Debug, Clone, Copy)]
enum Expectation {
    /// The query plan must avoid full table/index scans (excluding SQLite's
    /// `SCAN CONSTANT ROW`, `SCAN json_each VIRTUAL TABLE`, co-routine
    /// `SCAN (subquery-...)`, and explicitly allowed partial-index scans) and
    /// must include every required index/search substring.
    Indexed {
        required_substrings: &'static [&'static str],
        allowed_partial_scans: &'static [&'static str],
    },
    /// Known slow plan tracked for index or SQL remediation. The gate asserts
    /// that the bad plan fragment is still present so that once an index or
    /// query rewrite fixes it, the test fails loudly and prompts promotion to
    /// `Expectation::Indexed`.
    KnownBadScan {
        current_bad_signal: &'static str,
        note: &'static str,
    },
}

struct QueryCase {
    name: &'static str,
    source: &'static str,
    sql: String,
    params: fn() -> Vec<Value>,
    expectation: Expectation,
}

const CHART_WITH_MERGED_SUBQUERY: &str = "SELECT c.id FROM chart c \
     WHERE c.id = ?1 \
        OR (c.patient_id = (SELECT owner.patient_id FROM chart owner \
                            WHERE owner.id = ?1 AND owner.role = 'office') \
            AND c.role = 'merged' AND c.record_state = 'active')";

fn text(value: &str) -> Value {
    Value::Text(value.to_string())
}

fn no_params() -> Vec<Value> {
    Vec::new()
}

fn cases() -> Vec<QueryCase> {
    vec![
        // --- Indexed baseline guards ---
        QueryCase {
            name: "commands_audit_read_once",
            source: "src/commands.rs",
            sql: "SELECT EXISTS(SELECT 1 FROM audit_event \
                  WHERE user_id = ?1 AND action = ?2 AND patient_id = ?3 \
                    AND command_id IS NULL AND outcome = 'success' AND occurred_at >= ?4)"
                .to_string(),
            params: || {
                vec![
                    text("u1"),
                    text("search_people"),
                    text("p1"),
                    text("2026-01-01T00:00:00Z"),
                ]
            },
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH audit_event USING INDEX audit_event_read_once (user_id=? AND action=? AND patient_id=? AND occurred_at>?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "commands_audit_event_max_position",
            source: "src/commands.rs",
            sql: "SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event".to_string(),
            params: no_params,
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH audit_event USING COVERING INDEX sqlite_autoindex_audit_event_2",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "chart_events_stream_tail",
            source: "src/chart_events.rs",
            sql: "SELECT stream_seq, hash FROM chart_event \
                  WHERE stream_type = ?1 AND stream_id = ?2 \
                  ORDER BY stream_seq DESC LIMIT 1"
                .to_string(),
            params: || vec![text("procedure"), text("pr1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH chart_event USING INDEX sqlite_autoindex_chart_event_3 (stream_type=? AND stream_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "chart_state_procedures_for_chart",
            source: "src/chart_state.rs",
            sql: format!(
                "SELECT procedure.id, procedure.service_date \
                 FROM procedure \
                 WHERE procedure.chart_id IN ({CHART_WITH_MERGED_SUBQUERY})"
            ),
            params: || vec![text("c1")],
            expectation: Expectation::Indexed {
                required_substrings: &["SEARCH procedure USING INDEX procedure_chart (chart_id=?)"],
                allowed_partial_scans: &[],
            },
        },
        // --- Day Book hot queries ---
        QueryCase {
            name: "day_book_balance_cents_by_patient",
            source: "src/receipts.rs",
            sql: "SELECT line.responsible_person_id, SUM(line.debit_cents) - SUM(line.credit_cents) \
                  FROM journal_line line \
                  JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
                  JOIN chart ON chart.id = line.chart_id AND chart.role IN ('office', 'merged') \
                  WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
                  GROUP BY line.responsible_person_id"
                .to_string(),
            params: || vec![text("[\"person1\"]")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH line USING INDEX journal_line_responsible_person (responsible_person_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "day_book_nearby_reservations",
            source: "src/day_book.rs",
            sql: "SELECT appointment_id, operatory_id, provider_id, patient_id, starts_at, ends_at \
                  FROM resource_reservation \
                  WHERE office_id = ?1 AND released_at IS NULL AND starts_at >= ?2 AND starts_at < ?3 \
                  ORDER BY starts_at, id"
                .to_string(),
            params: || {
                vec![
                    text("o1"),
                    text("2026-01-01T00:00:00Z"),
                    text("2026-01-04T00:00:00Z"),
                ]
            },
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH resource_reservation USING INDEX resource_reservation_active_office (office_id=? AND starts_at>? AND starts_at<?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "day_book_no_show_ids",
            source: "src/day_book.rs",
            sql: "SELECT id FROM appointment \
                  WHERE office_id = ?1 AND status = ?2 AND starts_local >= ?3 AND starts_local < ?4 \
                    AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                                    WHERE replacement.replaces_appointment_id = appointment.id) \
                  ORDER BY starts_local, id"
                .to_string(),
            params: || {
                vec![
                    text("o1"),
                    text("no-show"),
                    text("2026-01-02T00:00:00"),
                    text("2026-01-03T00:00:00"),
                ]
            },
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH appointment USING COVERING INDEX appointment_office_status_starts (office_id=? AND status=? AND starts_local>? AND starts_local<?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "day_book_cancelled_production_cents",
            source: "src/day_book.rs",
            sql: "SELECT appointment.id, live_cancel.occurred_at \
                  FROM appointment_event live_cancel \
                  JOIN appointment ON appointment.id = live_cancel.appointment_id \
                  WHERE live_cancel.type = ?3 \
                    AND live_cancel.occurred_at >= ?5 \
                    AND live_cancel.occurred_at < ?6 \
                    AND appointment.office_id = ?1 \
                    AND appointment.status = ?2 \
                    AND live_cancel.id = ( \
                        SELECT candidate.id FROM appointment_event candidate \
                        WHERE candidate.appointment_id = appointment.id \
                          AND candidate.type = ?3 \
                          AND NOT EXISTS ( \
                              SELECT 1 FROM appointment_event undone \
                              WHERE undone.undoes_event_id = candidate.id \
                                AND undone.type = ?4) \
                        ORDER BY candidate.position DESC LIMIT 1) \
                    AND NOT EXISTS ( \
                        SELECT 1 FROM appointment replacement \
                        WHERE replacement.replaces_appointment_id = appointment.id)"
                .to_string(),
            params: || {
                vec![
                    text("o1"),
                    text("cancelled"),
                    text("cancelled"),
                    text("undone"),
                    text("2026-01-01T00:00:00Z"),
                    text("2026-01-04T00:00:00Z"),
                ]
            },
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH live_cancel USING COVERING INDEX appointment_event_type_occurred (type=? AND occurred_at>? AND occurred_at<?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "schedule_busy_segments_in_office",
            source: "src/preference_zones.rs",
            sql: "SELECT r.starts_at, r.ends_at, r.office_id, \
                         COALESCE(o.require_inter_office_travel_minutes, 0) \
                  FROM resource_reservation r \
                  LEFT JOIN office o ON o.id = r.office_id \
                  WHERE r.released_at IS NULL AND r.provider_id = ?1 \
                    AND r.ends_at > ?3 AND r.starts_at < ?4 \
                    AND (?2 IS NULL OR r.appointment_id IS NULL OR r.appointment_id <> ?2)"
                .to_string(),
            params: || {
                vec![
                    text("prov1"),
                    Value::Null,
                    text("2026-01-01T00:00:00Z"),
                    text("2026-01-03T00:00:00Z"),
                ]
            },
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH r USING INDEX resource_reservation_active_provider_ends (provider_id=? AND ends_at>?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        // --- Chart & Ledger hot queries ---
        QueryCase {
            name: "receipts_raw_open_receivables_single_person",
            source: "src/receipts.rs",
            sql: "SELECT chart.patient_id, line.procedure_id, line.office_id, \
                         COALESCE(procedure.service_date, MIN(entry.occurred_on)), \
                         SUM(line.debit_cents) - SUM(line.credit_cents) \
                  FROM journal_line line \
                  JOIN journal_entry entry ON entry.id = line.entry_id \
                  JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
                  JOIN chart ON chart.id = line.chart_id AND chart.role IN ('office', 'merged') \
                  LEFT JOIN procedure ON procedure.id = line.procedure_id \
                  WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
                    AND (?2 IS NULL OR entry.occurred_on <= ?2) \
                  GROUP BY chart.patient_id, line.procedure_id, line.office_id \
                  HAVING SUM(line.debit_cents) - SUM(line.credit_cents) <> 0 \
                  ORDER BY chart.patient_id, line.procedure_id, line.office_id"
                .to_string(),
            params: || vec![text("[\"person1\"]"), Value::Null],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH line USING INDEX journal_line_responsible_person (responsible_person_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "receipts_ledger_rows_charge",
            source: "src/receipts.rs",
            sql: "SELECT entry.id, entry.occurred_on, line.id, line.procedure_id, \
                         NULL, NULL, NULL, line.credit_cents \
                  FROM journal_line line \
                  JOIN account ON account.id = line.account_id AND account.role = 'production' \
                  JOIN journal_entry entry ON entry.id = line.entry_id \
                  WHERE line.credit_cents > 0 AND line.procedure_id IS NOT NULL \
                    AND entry.reverses_id IS NULL \
                    AND entry.id IN (SELECT DISTINCT charged.entry_id \
                                     FROM journal_line charged \
                                     JOIN account receivable ON receivable.id = charged.account_id \
                                                            AND receivable.role = 'accounts_receivable' \
                                     WHERE charged.responsible_person_id IN (SELECT value FROM json_each(?1))) \
                  ORDER BY line.id"
                .to_string(),
            params: || vec![text("[\"person1\"]")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH charged USING INDEX journal_line_responsible_person (responsible_person_id=?)",
                    "SEARCH line USING INDEX journal_line_entry (entry_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "lists_candidates_single_chart_recall",
            source: "src/lists.rs",
            sql: "SELECT COALESCE(patient.recall_interval_months, recall_setting.interval_months), \
                         MAX(procedure.service_date), patient.recall_from \
                  FROM chart office_chart \
                  JOIN patient ON patient.id = office_chart.patient_id \
                  LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
                  JOIN chart src_chart ON src_chart.patient_id = patient.id \
                                      AND src_chart.role IN ('office', 'merged') \
                                      AND src_chart.record_state = ?2 \
                  JOIN procedure ON procedure.chart_id = src_chart.id \
                  WHERE office_chart.id = ?1 \
                    AND office_chart.role = 'office' \
                    AND office_chart.record_state = ?2 \
                    AND patient.record_state = ?2 \
                    AND procedure.status = ?3 \
                    AND EXISTS ( \
                        SELECT 1 FROM recall_trigger_code rtc \
                        JOIN procedurecode pc ON pc.id = rtc.procedure_code_id \
                        WHERE rtc.procedure_code_id = procedure.procedure_code_id \
                          AND pc.practice_id = patient.practice_id \
                    ) \
                  GROUP BY office_chart.id"
                .to_string(),
            params: || vec![text("c1"), text("active"), text("completed")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH office_chart USING PRIMARY KEY (id=?)",
                    "SEARCH procedure USING INDEX procedure_chart (chart_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "receipts_active_claim_lines",
            source: "src/receipts.rs",
            sql: "SELECT claim.id, claim.submitted_at, claim.status, claim.follows_claim_id, \
                         claim.next_coverage_id, line.procedure_id, line.open_cents, line.fee_cents, \
                         line.allowed_cents, line.expected_cents, procedure.provider_id, \
                         coverage.insurance_plan_id, \
                         COALESCE((SELECT ipofs.allowed_fee_schedule_id \
                                   FROM insurance_plan_office_fee_schedule ipofs \
                                   WHERE ipofs.insurance_plan_id = plan.id \
                                     AND ipofs.office_id = procedure.office_id), \
                                  plan.allowed_fee_schedule_id), \
                         plan.plan_kind = 'dhmo' \
                  FROM claim_line line \
                  JOIN claim ON claim.id = line.claim_id \
                  JOIN procedure ON procedure.id = line.procedure_id \
                  JOIN coverage ON coverage.id = claim.coverage_id \
                  JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
                  WHERE line.procedure_id IN (SELECT value FROM json_each(?1)) \
                    AND claim.status IN ('created', 'submitted', 'acknowledged', 'rejected', 'denied', 'adjudicated') \
                  ORDER BY claim.submitted_at, claim.id, line.line_number"
                .to_string(),
            params: || vec![text("[\"proc1\"]")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH line USING INDEX claim_line_procedure (procedure_id=?)",
                    "SEARCH claim USING PRIMARY KEY (id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "chart_events_created_positions",
            source: "src/chart_events.rs",
            sql: format!(
                "SELECT stream_id, position FROM chart_event \
                 WHERE chart_id IN ({CHART_WITH_MERGED_SUBQUERY}) \
                   AND stream_type = ?2 AND type = ?3"
            ),
            params: || vec![text("c1"), text("procedure"), text("procedure_recorded")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH chart_event USING COVERING INDEX chart_event_chart_stream_type (chart_id=? AND stream_type=? AND type=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        // --- People search ---
        QueryCase {
            name: "patients_matching_patients",
            source: "src/patients.rs",
            sql: "SELECT person.id, patient.id, person.first_name, person.last_name, person.birth_date \
                  FROM ( \
                    SELECT id, last_name, first_name FROM person \
                    WHERE record_state = ?1 \
                      AND instr(lower(first_name || ' ' || last_name), ?2) > 0 \
                    ORDER BY last_name COLLATE NOCASE, first_name COLLATE NOCASE, id \
                  ) matched \
                  JOIN person ON person.id = matched.id \
                  JOIN patient ON patient.person_id = person.id \
                  WHERE patient.record_state = ?1 \
                    AND (?3 IS NULL \
                         OR patient.home_office_id IN (SELECT value FROM json_each(?3)) \
                         OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                                    WHERE c.patient_id = patient.id \
                                      AND a.office_id IN (SELECT value FROM json_each(?3))) \
                         OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                                    WHERE c.patient_id = patient.id \
                                      AND p.office_id IN (SELECT value FROM json_each(?3)))) \
                  ORDER BY matched.last_name COLLATE NOCASE, matched.first_name COLLATE NOCASE, patient.id \
                  LIMIT ?4"
                .to_string(),
            params: || vec![text("active"), text("garcia"), Value::Null, Value::Integer(20)],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH person USING COVERING INDEX person_record_last_first (record_state=?)",
                    "SEARCH person USING PRIMARY KEY (id=?)",
                    "SEARCH patient USING INDEX patient_person (person_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "patients_matching_persons",
            source: "src/patients.rs",
            sql: "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
                  FROM ( \
                    SELECT id, last_name, first_name FROM person \
                    WHERE record_state = ?1 \
                      AND instr(lower(first_name || ' ' || last_name), ?2) > 0 \
                    ORDER BY last_name COLLATE NOCASE, first_name COLLATE NOCASE, id \
                  ) matched \
                  JOIN person ON person.id = matched.id \
                  LEFT JOIN patient ON patient.person_id = person.id AND patient.record_state = ?1 \
                  WHERE (?3 IS NULL \
                         OR patient.id IS NULL \
                         OR patient.home_office_id IN (SELECT value FROM json_each(?3)) \
                         OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                                    WHERE c.patient_id = patient.id \
                                      AND a.office_id IN (SELECT value FROM json_each(?3))) \
                         OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                                    WHERE c.patient_id = patient.id \
                                      AND p.office_id IN (SELECT value FROM json_each(?3)))) \
                  ORDER BY matched.last_name COLLATE NOCASE, matched.first_name COLLATE NOCASE, \
                           matched.id, patient.id \
                  LIMIT ?4"
                .to_string(),
            params: || vec![text("active"), text("maya"), Value::Null, Value::Integer(20)],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH person USING COVERING INDEX person_record_last_first (record_state=?)",
                    "SEARCH person USING PRIMARY KEY (id=?)",
                    "SEARCH patient USING INDEX patient_person (person_id=?) LEFT-JOIN",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "patients_find_people",
            source: "src/patients.rs",
            sql: "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
                  FROM person LEFT JOIN patient ON patient.person_id = person.id \
                  WHERE person.record_state = ?4 \
                    AND person.first_name = ?1 COLLATE NOCASE \
                    AND person.last_name = ?2 COLLATE NOCASE \
                    AND (?3 IS NULL OR person.birth_date = ?3) \
                  ORDER BY person.id, patient.id"
                .to_string(),
            params: || vec![text("Jane"), text("Doe"), Value::Null, text("active")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH person USING INDEX person_record_first_last (record_state=? AND first_name=? AND last_name=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        // --- Audit, financial reporting, exceptions, lists, workflows ---
        QueryCase {
            name: "access_review_audit_event_denials",
            source: "src/access_review.rs",
            sql: "SELECT user_id, permission, occurred_at FROM audit_event \
                  WHERE outcome = 'denied' AND permission IS NOT NULL AND occurred_at >= ?1"
                .to_string(),
            params: || vec![text("2026-01-01T00:00:00Z")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH audit_event USING INDEX audit_event_denied_occurred (occurred_at>?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "reports_selected_lines_journal_date_range",
            source: "src/reports.rs",
            sql: "SELECT line.id, line.office_id, line.credit_cents - line.debit_cents, \
                         line.responsible_person_id, entry.occurred_on, line.procedure_id, \
                         COALESCE(line.provider_id, \
                                  (SELECT provider_id FROM procedure WHERE id = line.procedure_id)), \
                         line.claim_id \
                  FROM journal_line line \
                  JOIN journal_entry entry ON entry.id = line.entry_id \
                  JOIN command ON command.id = entry.command_id \
                  JOIN account ON account.id = line.account_id \
                  WHERE entry.practice_id = ?1 AND entry.occurred_on <= ?2 \
                    AND (?3 IS NULL OR entry.occurred_on >= ?3) \
                    AND account.practice_id = entry.practice_id AND account.role = ?4 \
                    AND (?5 IS NULL OR line.office_id = ?5) \
                  ORDER BY line.id"
                .to_string(),
            params: || {
                vec![
                    text("pr1"),
                    text("2026-01-31"),
                    text("2026-01-01"),
                    text("production"),
                    Value::Null,
                ]
            },
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH line USING INDEX journal_line_account (account_id=?)",
                note: "optional (?3 IS NULL OR entry.occurred_on >= ?3) in reports.rs prevents journal_entry_practice_occurred drive without range split",
            },
        },
        QueryCase {
            name: "exceptions_unsigned_clinical_notes",
            source: "src/exceptions.rs",
            sql: "SELECT n.id, patient.home_office_id, n.chart_id, patient.id, \
                         person.last_name || ', ' || person.first_name, \
                         n.revision_event_id \
                  FROM note n \
                  JOIN chart ON chart.id = n.chart_id \
                  JOIN patient ON patient.id = chart.patient_id \
                  JOIN person ON person.id = patient.person_id \
                  WHERE n.signed_event_id IS NULL \
                    AND patient.record_state = ?1"
                .to_string(),
            params: || vec![text("active")],
            expectation: Expectation::Indexed {
                required_substrings: &["SCAN n USING INDEX note_unsigned_chart"],
                allowed_partial_scans: &["SCAN n USING INDEX note_unsigned_chart"],
            },
        },
        QueryCase {
            name: "exceptions_aged_or_denied_claims",
            source: "src/exceptions.rs",
            sql: "SELECT c.id, c.chart_id, patient.id, carrier.name, c.status, \
                         c.submitted_at, c.last_event_id, c.appeal_due_on \
                  FROM claim c \
                  JOIN carrier ON carrier.id = c.carrier_id \
                  JOIN chart ON chart.id = c.chart_id \
                  JOIN patient ON patient.id = chart.patient_id \
                  JOIN person ON person.id = patient.person_id \
                  WHERE c.status NOT IN (?1, ?2) \
                    AND patient.record_state = ?3"
                .to_string(),
            params: || vec![text("closed"), text("discarded"), text("active")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN c USING INDEX claim_status_submitted",
                note: "bound-parameter NOT IN (?1, ?2) in exceptions.rs scans full claim_status_submitted index instead of a partial active-claim index",
            },
        },
        QueryCase {
            name: "exceptions_overdue_lab_cases",
            source: "src/exceptions.rs",
            sql: "SELECT lc.id, COALESCE(appt.office_id, patient.home_office_id), lc.chart_id, \
                         patient.id, person.last_name || ', ' || person.first_name, \
                         lab.name, lc.material, lc.due_on \
                  FROM lab_case lc \
                  JOIN lab ON lab.id = lc.lab_id \
                  JOIN chart ON chart.id = lc.chart_id \
                  JOIN patient ON patient.id = chart.patient_id \
                  JOIN person ON person.id = patient.person_id \
                  LEFT JOIN appointment appt ON appt.id = lc.appointment_id \
                  WHERE lc.stage <> ?1 \
                    AND patient.record_state = ?2"
                .to_string(),
            params: || vec![text("received"), text("active")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN lc USING INDEX lab_case_stage_due",
                note: "bound-parameter stage <> ?1 in exceptions.rs scans full lab_case_stage_due index instead of a partial open-lab-case index",
            },
        },
        QueryCase {
            name: "lists_short_notice_appointments",
            source: "src/lists.rs",
            sql: "SELECT appointment.id, appointment.chart_id, appointment.office_id, appointment.starts_local \
                  FROM appointment \
                  JOIN chart ON chart.id = appointment.chart_id \
                  JOIN patient ON patient.id = chart.patient_id \
                  JOIN person ON person.id = patient.person_id \
                  WHERE appointment.asap = 1 AND appointment.status = ?1 \
                    AND person.deceased_on IS NULL \
                  ORDER BY appointment.starts_local, appointment.id"
                .to_string(),
            params: || vec![text("scheduled")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH appointment USING INDEX appointment_asap_status_starts (status=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "workflows_load_active_rules",
            source: "src/workflows/runner.rs",
            sql: "SELECT r.id, r.office_id, r.debounce_seconds, r.max_recursion_depth, \
                         v.id, v.trigger_kind, v.trigger_json, v.criteria_json, v.actions_json \
                  FROM workflow_rule r \
                  JOIN workflow_rule_version v \
                    ON v.rule_id = r.id AND v.version_number = r.active_version_number \
                  WHERE r.status = ?1 AND v.trigger_kind = ?2 \
                  ORDER BY r.id ASC"
                .to_string(),
            params: || vec![text("active"), text("domain_event")],
            expectation: Expectation::Indexed {
                required_substrings: &["SEARCH r USING INDEX workflow_rule_status (status=?)"],
                allowed_partial_scans: &[],
            },
        },
        // --- Composite-index prefix pins (replacing dropped redundant single/prefix indexes) ---
        QueryCase {
            name: "prefix_appointment_office",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, chart_id FROM appointment WHERE office_id = ?1".to_string(),
            params: || vec![text("o1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH appointment USING INDEX appointment_office_status_starts (office_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_appointment_office_status",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, chart_id FROM appointment WHERE office_id = ?1 AND status = ?2"
                .to_string(),
            params: || vec![text("o1"), text("scheduled")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH appointment USING INDEX appointment_office_status_starts (office_id=? AND status=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_appointment_event_appointment",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, occurred_at FROM appointment_event WHERE appointment_id = ?1"
                .to_string(),
            params: || vec![text("a1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH appointment_event USING INDEX appointment_event_appointment_type_position (appointment_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_chart_event_chart",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, recorded_at FROM chart_event WHERE chart_id = ?1".to_string(),
            params: || vec![text("c1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH chart_event USING INDEX chart_event_chart_stream_type (chart_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_journal_entry_practice",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, state FROM journal_entry WHERE practice_id = ?1".to_string(),
            params: || vec![text("p1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH journal_entry USING INDEX journal_entry_practice_occurred (practice_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_benefit_accumulator_adjustment_coverage",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, used_cents FROM benefit_accumulator_adjustment WHERE coverage_id = ?1"
                .to_string(),
            params: || vec![text("cov1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH benefit_accumulator_adjustment USING INDEX benefit_accumulator_adjustment_lookup (coverage_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_office_heartbeat_office",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, skew_ms FROM office_heartbeat WHERE office_id = ?1".to_string(),
            params: || vec![text("o1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH office_heartbeat USING INDEX office_heartbeat_pc_recorded (office_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_staff_task_office",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, title FROM staff_task WHERE office_id = ?1".to_string(),
            params: || vec![text("o1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH staff_task USING INDEX staff_task_office_status_due (office_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
        QueryCase {
            name: "prefix_workflow_in_app_alert_patient",
            source: "schema/prakari/schema.sql",
            sql: "SELECT id, title FROM workflow_in_app_alert WHERE patient_id = ?1".to_string(),
            params: || vec![text("pat1")],
            expectation: Expectation::Indexed {
                required_substrings: &[
                    "SEARCH workflow_in_app_alert USING INDEX workflow_in_app_alert_active (patient_id=?)",
                ],
                allowed_partial_scans: &[],
            },
        },
    ]
}

fn explain_plan(db: &Db, sql: &str, values: &[Value]) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap_or_else(|err| panic!("failed to explain query:\n{sql}\nerror: {err}"));
    statement
        .query_map(rusqlite::params_from_iter(values.iter()), |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn is_disallowed_scan(line: &str, allowed_partial_scans: &[&str]) -> bool {
    line.starts_with("SCAN ")
        && !line.starts_with("SCAN CONSTANT ROW")
        && !line.starts_with("SCAN json_each VIRTUAL TABLE")
        && !line.starts_with("SCAN (subquery-")
        && !allowed_partial_scans.contains(&line)
}

fn check_case(db: &Db, case: &QueryCase) -> Vec<String> {
    let values = (case.params)();
    let plan = explain_plan(db, &case.sql, &values);
    let joined = plan.join("\n");
    match case.expectation {
        Expectation::Indexed {
            required_substrings,
            allowed_partial_scans,
        } => {
            let bad_scans: Vec<&str> = plan
                .iter()
                .map(String::as_str)
                .filter(|line| is_disallowed_scan(line, allowed_partial_scans))
                .collect();
            assert!(
                bad_scans.is_empty(),
                "query '{}' ({}) regressed to a full scan: {:?}\nfull plan:\n{joined}",
                case.name,
                case.source,
                bad_scans
            );
            for required in required_substrings {
                assert!(
                    joined.contains(required),
                    "query '{}' ({}) lost expected plan fragment '{required}'\nfull plan:\n{joined}",
                    case.name,
                    case.source
                );
            }
        }
        Expectation::KnownBadScan {
            current_bad_signal,
            note,
        } => {
            assert!(
                joined.contains(current_bad_signal),
                "query '{}' ({}) no longer matches known bad plan '{current_bad_signal}' ({note}) \
                 — promote it to Expectation::Indexed!\nfull plan:\n{joined}",
                case.name,
                case.source
            );
        }
    }
    plan
}

#[test]
fn hot_query_plans_match_gate_expectations() {
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    for case in cases() {
        check_case(&db, &case);
    }
}

#[test]
fn hot_query_plans_before_and_after_pragma_optimize() {
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    let query_cases = cases();

    let before: Vec<Vec<String>> = query_cases
        .iter()
        .map(|case| {
            let values = (case.params)();
            explain_plan(&db, &case.sql, &values)
        })
        .collect();

    db.conn().execute_batch("PRAGMA optimize(0x10002)").unwrap();

    let after: Vec<Vec<String>> = query_cases
        .iter()
        .map(|case| {
            let values = (case.params)();
            explain_plan(&db, &case.sql, &values)
        })
        .collect();

    let mut changed = 0usize;
    eprintln!("\n=== EXPLAIN QUERY PLAN summary (before vs after PRAGMA optimize(0x10002)) ===");
    for ((case, plan_before), plan_after) in query_cases.iter().zip(&before).zip(&after) {
        let status = match case.expectation {
            Expectation::Indexed { .. } => "INDEXED",
            Expectation::KnownBadScan { .. } => "KNOWN_BAD",
        };
        let diff_tag = if plan_before == plan_after {
            "unchanged"
        } else {
            changed += 1;
            "CHANGED"
        };
        eprintln!("\n[{status} | {diff_tag}] {} ({})", case.name, case.source);
        for line in plan_before {
            eprintln!("  before: {line}");
        }
        if plan_before != plan_after {
            for line in plan_after {
                eprintln!("  after:  {line}");
            }
        }
    }
    eprintln!(
        "\n=== Total queries: {}, changed by PRAGMA optimize(0x10002): {} ===\n",
        query_cases.len(),
        changed
    );
}

#[test]
fn writable_open_populates_sqlite_stat1_and_read_only_connections_do_not_error() {
    let dir = crate::common::unique_temp_dir("query_plans_optimize");
    let path = dir.join("office.sqlite");

    {
        let db = Db::create_prakari_file(&path, Clock::System).unwrap();
        db.conn()
            .execute_batch(
                "INSERT INTO practice (id, name, timezone) VALUES ('P1', 'Test Dental', 'America/Denver');
                 INSERT INTO building (id, street, city, region, postal_code, timezone)
                   VALUES ('B1', '1 Main St', 'Denver', 'CO', '80202', 'America/Denver');
                 INSERT INTO office (id, practice_id, building_id, name)
                   VALUES ('O1', 'P1', 'B1', 'Denver');",
            )
            .unwrap();
    }

    let writable = Db::open_prakari(&path, Clock::System).unwrap();
    let stat_rows: i64 = writable
        .conn()
        .query_row("SELECT COUNT(*) FROM sqlite_stat1", [], |row| row.get(0))
        .unwrap();
    assert!(
        stat_rows > 0,
        "PRAGMA optimize(0x10002) on writable open should populate sqlite_stat1"
    );

    let report_reader = writable.report_reader(&path).unwrap();
    let auth_reader = writable.auth_reader(&path).unwrap();
    let direct_ro = Db::open_prakari_for_reading(&path, Clock::System).unwrap();
    for reader in [&report_reader, &auth_reader, &direct_ro] {
        let count: i64 = reader
            .conn()
            .query_row("SELECT COUNT(*) FROM office", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }
    drop(report_reader);
    drop(auth_reader);
    drop(direct_ro);
    drop(writable);
}

#[test]
fn create_file_skips_close_optimize_and_open_analyzes_skewed_tables_without_sample_cap() {
    let dir = crate::common::unique_temp_dir("query_plans_skewed_stat1");
    let path = dir.join("office.sqlite");

    {
        let db = Db::create_prakari_file(&path, Clock::System).unwrap();
        db.conn()
            .execute_batch(
                "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 500)
                 INSERT INTO person (id, first_name, last_name, record_state)
                 SELECT printf('01P_A%05d', x), 'A', printf('AA_%03d', x % 250), 'active' FROM cnt;
                 WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 4000)
                 INSERT INTO person (id, first_name, last_name, record_state)
                 SELECT printf('01P_Z%05d', x), 'Z', 'ZZ_HEAVY', 'active' FROM cnt;",
            )
            .unwrap();
        // Query once during seeding to simulate bulk-import/seeder reads before close.
        let _: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM person WHERE record_state = 'active' AND last_name = 'AA_001'",
                [],
                |row| row.get(0),
            )
            .unwrap();
    }

    // Creating and closing a brand-new DB must not poison sqlite_stat1 via close-time sampling.
    {
        let ro = Db::open_prakari_for_reading(&path, Clock::System).unwrap();
        let has_stat1: bool = ro
            .conn()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_stat1')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            !has_stat1,
            "create_prakari_file must not run close-time PRAGMA optimize before open_prakari"
        );
    }

    // First writable open must produce full-scan statistics matching exact ANALYZE.
    let writable = Db::open_prakari(&path, Clock::System).unwrap();
    let stat_on_open: String = writable
        .conn()
        .query_row(
            "SELECT stat FROM sqlite_stat1 WHERE tbl = 'person' AND idx = 'person_record_last_first'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    writable.conn().execute_batch("ANALYZE person").unwrap();
    let stat_exact: String = writable
        .conn()
        .query_row(
            "SELECT stat FROM sqlite_stat1 WHERE tbl = 'person' AND idx = 'person_record_last_first'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        stat_on_open, stat_exact,
        "optimize_on_open must match exact ANALYZE rather than a 400-row sample"
    );
}
