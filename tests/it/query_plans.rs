use prakari::db::{Clock, Db};
use rusqlite::types::Value;

#[derive(Debug, Clone, Copy)]
enum Expectation {
    /// The query plan must avoid full table/index scans (excluding SQLite's
    /// `SCAN CONSTANT ROW` and `SCAN json_each VIRTUAL TABLE` rows) and must
    /// include every required index/search substring.
    Indexed {
        required_substrings: &'static [&'static str],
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

const CANONICAL_LINE_PERSON: &str = "COALESCE(\
    (SELECT target_p.person_id \
     FROM patient src_p \
     JOIN patient target_p ON target_p.id = src_p.merged_into_patient_id \
     WHERE src_p.person_id = line.responsible_person_id), \
    line.responsible_person_id)";

const CANONICAL_CHARGED_PERSON: &str = "COALESCE(\
    (SELECT target_p.person_id \
     FROM patient src_p \
     JOIN patient target_p ON target_p.id = src_p.merged_into_patient_id \
     WHERE src_p.person_id = charged.responsible_person_id), \
    charged.responsible_person_id)";

const RESPONSIBLE_PERSON_EXPR: &str = "COALESCE(\
    (SELECT person_id FROM responsible_party \
     WHERE patient_id = patient.id AND effective_to IS NULL), \
    patient.person_id)";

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
            },
        },
        // --- Day Book hot queries ---
        QueryCase {
            name: "day_book_balance_cents_by_patient",
            source: "src/receipts.rs",
            sql: format!(
                "SELECT patient.id, CAST(COALESCE(( \
                    SELECT SUM(line.debit_cents) - SUM(line.credit_cents) \
                    FROM journal_line line \
                    JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
                    JOIN chart ON chart.id = line.chart_id AND chart.role IN ('office', 'merged') \
                    WHERE {CANONICAL_LINE_PERSON} = {RESPONSIBLE_PERSON_EXPR} \
                 ), 0) AS INTEGER) AS day_book_balance \
                 FROM patient WHERE patient.id IN (SELECT value FROM json_each(?1))"
            ),
            params: || vec![text("[\"p1\"]")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN line USING INDEX journal_line_chart",
                note: "canonical_person_expr defeats journal_line_responsible_person, scanning all AR lines per patient",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH resource_reservation USING INDEX resource_reservation_office (office_id=?)",
                note: "missing partial index on (office_id, starts_at) WHERE released_at IS NULL; scans full office history and sorts in temp B-tree",
            },
        },
        QueryCase {
            name: "day_book_no_show_ids",
            source: "src/day_book.rs",
            sql: "SELECT id FROM appointment \
                  WHERE office_id = ?1 AND status = ?2 AND substr(starts_local, 1, 10) = ?3 \
                    AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                                    WHERE replacement.replaces_appointment_id = appointment.id) \
                  ORDER BY starts_local, id"
                .to_string(),
            params: || vec![text("o1"), text("no-show"), text("2026-01-02")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH appointment USING INDEX appointment_office_status (office_id=? AND status=?)",
                note: "non-sargable substr(starts_local, 1, 10) and missing starts_local in appointment_office_status; scans all historical no-shows",
            },
        },
        QueryCase {
            name: "day_book_cancelled_production_cents",
            source: "src/day_book.rs",
            sql: "SELECT appointment.id, live_cancel.occurred_at \
                  FROM appointment \
                  JOIN appointment_event live_cancel ON live_cancel.id = ( \
                      SELECT candidate.id FROM appointment_event candidate \
                      WHERE candidate.appointment_id = appointment.id \
                        AND candidate.type = ?3 \
                        AND NOT EXISTS ( \
                            SELECT 1 FROM appointment_event undone \
                            WHERE undone.undoes_event_id = candidate.id \
                              AND undone.type = ?4) \
                      ORDER BY candidate.position DESC LIMIT 1) \
                  WHERE appointment.office_id = ?1 \
                    AND appointment.status = ?2 \
                    AND live_cancel.occurred_at >= ?5 \
                    AND live_cancel.occurred_at < ?6 \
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH appointment USING COVERING INDEX appointment_office_status (office_id=? AND status=?)",
                note: "scans all historical cancelled appointments in office instead of driving from appointment_event(type, occurred_at)",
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
                    AND (?2 IS NULL OR r.appointment_id IS NULL OR r.appointment_id <> ?2)"
                .to_string(),
            params: || vec![text("prov1"), Value::Null],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH r USING INDEX resource_reservation_active_provider (provider_id=?)",
                note: "unbounded lifetime reservation scan per provider; missing starts_at/ends_at date window bound",
            },
        },
        // --- Chart & Ledger hot queries ---
        QueryCase {
            name: "receipts_raw_open_receivables_single_person",
            source: "src/receipts.rs",
            sql: format!(
                "SELECT {CANONICAL_LINE_PERSON}, chart.patient_id, line.procedure_id, line.office_id, \
                        COALESCE(procedure.service_date, MIN(entry.occurred_on)), \
                        SUM(line.debit_cents) - SUM(line.credit_cents) \
                 FROM journal_line line \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
                 JOIN chart ON chart.id = line.chart_id AND chart.role IN ('office', 'merged') \
                 LEFT JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.responsible_person_id IS NOT NULL \
                   AND (?1 IS NULL OR {CANONICAL_LINE_PERSON} = ?1) \
                   AND (?2 IS NULL OR entry.occurred_on <= ?2) \
                 GROUP BY {CANONICAL_LINE_PERSON}, chart.patient_id, line.procedure_id, line.office_id \
                 HAVING SUM(line.debit_cents) - SUM(line.credit_cents) <> 0 \
                 ORDER BY {CANONICAL_LINE_PERSON}, chart.patient_id, line.procedure_id, line.office_id"
            ),
            params: || vec![text("person1"), Value::Null],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH line USING INDEX journal_line_responsible_person (responsible_person_id>?)",
                note: "canonical_person_expr turns equality lookup into full non-null range scan across all AR journal lines",
            },
        },
        QueryCase {
            name: "receipts_ledger_rows_charge",
            source: "src/receipts.rs",
            sql: format!(
                "SELECT entry.id, entry.occurred_on, line.id, line.procedure_id, \
                        NULL, NULL, NULL, line.credit_cents \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id AND account.role = 'production' \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 WHERE line.credit_cents > 0 AND line.procedure_id IS NOT NULL \
                   AND entry.reverses_id IS NULL \
                   AND EXISTS (SELECT 1 FROM journal_line charged \
                               JOIN account receivable ON receivable.id = charged.account_id \
                                                      AND receivable.role = 'accounts_receivable' \
                               WHERE charged.entry_id = entry.id AND {CANONICAL_CHARGED_PERSON} = ?1) \
                 ORDER BY line.id"
            ),
            params: || vec![text("person1")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN line",
                note: "full table scan of journal_line on every patient ledger open due to canonical_person_expr",
            },
        },
        QueryCase {
            name: "lists_candidates_single_chart_recall",
            source: "src/lists.rs",
            sql: "SELECT office_chart.id, patient.id, person.first_name || ' ' || person.last_name, \
                         patient.home_office_id, \
                         COALESCE(patient.recall_interval_months, recall_setting.interval_months), \
                         MAX(procedure.service_date), patient.recall_from, patient.recall_kind, \
                         patient.outreach_stop IS NOT NULL, person.deceased_on IS NOT NULL \
                  FROM chart office_chart \
                  JOIN patient ON patient.id = office_chart.patient_id \
                  JOIN person ON person.id = patient.person_id \
                  LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
                  JOIN procedurecode ON procedurecode.practice_id = patient.practice_id \
                  JOIN recall_trigger_code ON recall_trigger_code.procedure_code_id = procedurecode.id \
                  JOIN chart src_chart ON src_chart.patient_id = patient.id \
                                      AND src_chart.role IN ('office', 'merged') \
                                      AND src_chart.record_state = ?3 \
                  JOIN procedure ON procedure.chart_id = src_chart.id \
                                AND procedure.procedure_code_id = procedurecode.id \
                  WHERE office_chart.role = 'office' \
                    AND office_chart.record_state = ?3 \
                    AND patient.record_state = ?3 \
                    AND procedure.status = ?1 \
                    AND (?2 IS NULL OR office_chart.id = ?2) \
                  GROUP BY office_chart.id"
                .to_string(),
            params: || vec![text("completed"), text("c1"), text("active")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN procedure USING INDEX procedure_last_event",
                note: "optional (?2 IS NULL OR office_chart.id = ?2) defeats chart PK lookup on every single-chart open",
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
                  FROM claim \
                  JOIN claim_line line ON line.claim_id = claim.id \
                  JOIN procedure ON procedure.id = line.procedure_id \
                  JOIN coverage ON coverage.id = claim.coverage_id \
                  JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
                  WHERE claim.status IN ('created', 'submitted', 'acknowledged', 'rejected', 'denied', 'adjudicated') \
                  ORDER BY claim.submitted_at, claim.id, line.line_number"
                .to_string(),
            params: no_params,
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN line USING INDEX sqlite_autoindex_claim_line_1",
                note: "unscoped scan of all claim_line rows practice-wide; missing partial index on active claim.status and procedure scoping",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SEARCH chart_event USING INDEX sqlite_autoindex_chart_event_3 (stream_type=?)",
                note: "chooses stream_type index over chart_id without composite (chart_id, stream_type, type, position) index or ANALYZE stats",
            },
        },
        // --- People search ---
        QueryCase {
            name: "patients_listed_patients",
            source: "src/patients.rs",
            sql: "SELECT person.id, patient.id, person.first_name, person.last_name, person.birth_date, \
                         external_identifier.raw_value \
                  FROM person \
                  JOIN patient ON patient.person_id = person.id \
                  LEFT JOIN external_identifier \
                    ON external_identifier.target_id = patient.id \
                   AND external_identifier.entity_type = 'chart_number' \
                  WHERE person.record_state = ?1 \
                    AND patient.record_state = ?1 \
                  ORDER BY patient.id, external_identifier.id"
                .to_string(),
            params: || vec![text("active")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN patient",
                note: "unbounded full scan of all active patients into Rust memory on every search",
            },
        },
        QueryCase {
            name: "patients_listed_persons",
            source: "src/patients.rs",
            sql: "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
                  FROM person LEFT JOIN patient \
                    ON patient.person_id = person.id AND patient.record_state = ?1 \
                  WHERE person.record_state = ?1 \
                  ORDER BY person.last_name COLLATE NOCASE, person.first_name COLLATE NOCASE, \
                           person.id, patient.id"
                .to_string(),
            params: || vec![text("active")],
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN person",
                note: "unbounded full scan and temp B-tree sort of all active persons on every search",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN person",
                note: "missing NOCASE index on person(last_name, first_name)",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN audit_event",
                note: "audit_event lacks index on (outcome, occurred_at) or (occurred_at)",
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
                note: "journal_entry lacks (practice_id, occurred_on) index; date-range reports scan all historical lines for the account",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN n",
                note: "missing partial index on note(chart_id) WHERE signed_event_id IS NULL",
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
                current_bad_signal: "SCAN c",
                note: "missing partial index on active claim.status",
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
                current_bad_signal: "SCAN lc",
                note: "missing partial index on lab_case(due_on) WHERE stage <> 'received'",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN appointment",
                note: "missing partial index on appointment(starts_local) WHERE asap = 1 AND status = 'scheduled'",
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
            expectation: Expectation::KnownBadScan {
                current_bad_signal: "SCAN r",
                note: "missing partial index on workflow_rule(status) WHERE status = 'active'",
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

fn is_disallowed_scan(line: &str) -> bool {
    line.starts_with("SCAN ")
        && !line.starts_with("SCAN CONSTANT ROW")
        && !line.starts_with("SCAN json_each VIRTUAL TABLE")
}

fn check_case(db: &Db, case: &QueryCase) -> Vec<String> {
    let values = (case.params)();
    let plan = explain_plan(db, &case.sql, &values);
    let joined = plan.join("\n");
    match case.expectation {
        Expectation::Indexed {
            required_substrings,
        } => {
            let bad_scans: Vec<&str> = plan
                .iter()
                .map(String::as_str)
                .filter(|line| is_disallowed_scan(line))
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
