use crate::common::samples::{CROWN, PREDETERMINATION, text, x12};
use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{
    EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob, create_claim, post_eob,
    submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::{Clock, Db};
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{self, NewPredetermination, NewPredeterminationRequest};
use prakari::remittance::PaymentMethod;
use prakari::remittance_import::{self, Imported, Outcome};
use prakari::reports::catalog;
use prakari::reports::model::ReportRequest;

const CARRIER: &str = "01JA0000000000000000000800";
const PLAN: &str = "01JA0000000000000000000801";
const COVERAGE: &str = "01JA0000000000000000000802";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000803";
const BUILDUP_CODE: &str = "01JA0000000000000000000808";
const PROPHY_CODE: &str = "01JA0000000000000000000809";
const GRACE_COVERAGE: &str = "01JA0000000000000000000810";
const CROWN_FEE: i64 = 145_000;
const BUILDUP_FEE: i64 = 35_000;
const PROPHY_FEE: i64 = 12_000;
const CROWN_CLAIM_IN_SAMPLE: &str = "01JD3K7Q2M8X5V9R4T6W1Y0ZAB";
const REQUEST_IN_SAMPLE: &str = "01JD4A9C3E7G5H2K8M6N0P1QRS";
const TRACE_KEY_PREFIX: &str = "835:1941234567";

type LineFigures<'a> = (&'a str, &'a str, i64, i64, i64, i64, i64, Vec<&'a str>);

struct Office {
    books: Books,
    claim_id: String,
    crown_id: String,
    buildup_id: String,
}

struct Svc {
    code: &'static str,
    paid: i64,
    co: i64,
    pr: i64,
    allowed: Option<i64>,
    remark: Option<&'static str>,
    other: Vec<(&'static str, &'static str, i64)>,
}

impl Svc {
    fn charge(&self) -> i64 {
        self.paid
            + self.co
            + self.pr
            + self
                .other
                .iter()
                .map(|adjustment| adjustment.2)
                .sum::<i64>()
    }
}

fn svc(code: &'static str, paid: i64, co: i64, pr: i64, allowed: Option<i64>) -> Svc {
    Svc {
        code,
        paid,
        co,
        pr,
        allowed,
        remark: None,
        other: Vec::new(),
    }
}

fn crown_svc() -> Svc {
    svc("D2740", 59_000, 27_000, 59_000, Some(118_000))
}

fn buildup_svc() -> Svc {
    svc("D2950", 14_250, 6_500, 14_250, Some(28_500))
}

fn denied_svc(code: &'static str, co: i64) -> Svc {
    svc(code, 0, co, 0, None)
}

fn at_denver(day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, day, 12, 0, 0)
        .unwrap()
}

fn complete_and_charge(
    db: &Db,
    key: &str,
    chart_id: &str,
    code_id: &str,
    tooth: &str,
    surfaces: Option<&str>,
) -> String {
    complete_and_charge_at(db, key, chart_id, code_id, tooth, surfaces, PRAKARI_OFFICE)
}

fn complete_and_charge_at(
    db: &Db,
    key: &str,
    chart_id: &str,
    code_id: &str,
    tooth: &str,
    surfaces: Option<&str>,
    office_id: &str,
) -> String {
    let procedure_id = clinical::complete_procedure(
        db,
        &request(key, key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some(tooth),
                surfaces,
                region_kind: None,
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(db, &request(&format!("{key}-chg"), key), &procedure_id).unwrap();
    procedure_id
}

fn submitted_claim(
    db: &Db,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedures: &[&str],
) -> String {
    let claim_id = create_claim(
        db,
        &request(&format!("create-{key}"), key),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids: procedures,
        },
    )
    .unwrap();
    submit_claim_paper(db, &request(&format!("submit-{key}"), key), &claim_id).unwrap();
    claim_id
}

fn office() -> Office {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(at_denver(20)));
    let db = &books.db;
    execute(
        db,
        "UPDATE practice SET billing_npi = '1234567890', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [books.person_id.as_str()],
    );
    execute(
        db,
        "UPDATE provider SET npi = '1111111111' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        db,
        "UPDATE procedurecode SET code = 'D2740' WHERE id = ?1",
        [CODE],
    );
    insert_code(db, BUILDUP_CODE, "D2950");
    insert_code(db, PROPHY_CODE, "D1110");
    execute(
        db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2 AND procedure_code_id = ?3",
        rusqlite::params![CROWN_FEE, PRACTICE_SCHEDULE, CODE],
    );
    insert_fee(db, PRACTICE_SCHEDULE, BUILDUP_CODE, Some(BUILDUP_FEE));
    insert_fee(db, PRACTICE_SCHEDULE, PROPHY_CODE, Some(PROPHY_FEE));
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Delta allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(db, ALLOWED_SCHEDULE, CODE, Some(118_000));
    insert_fee(db, ALLOWED_SCHEDULE, BUILDUP_CODE, Some(28_500));
    insert_fee(db, ALLOWED_SCHEDULE, PROPHY_CODE, Some(9_600));
    execute(
        db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, 'PPO', ?4)",
        [PLAN, PRAKARI_PRACTICE, CARRIER, ALLOWED_SCHEDULE],
    );
    add_coverage(&books, COVERAGE, &books.chart_id, &books.person_id);
    let crown_id = complete_and_charge(db, "crown", &books.chart_id, CODE, "14", None);
    let buildup_id = complete_and_charge(
        db,
        "buildup",
        &books.chart_id,
        BUILDUP_CODE,
        "14",
        Some("MO"),
    );
    let claim_id = submitted_claim(
        db,
        "c1",
        &books.chart_id,
        COVERAGE,
        &[&crown_id, &buildup_id],
    );
    Office {
        books,
        claim_id,
        crown_id,
        buildup_id,
    }
}

fn add_coverage(books: &Books, id: &str, chart_id: &str, subscriber: &str) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
          member_id, group_number, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', 'MEM-1', 'GRP-1', '2020-01-01')",
        [id, chart_id, PLAN, subscriber],
    );
}

fn prophy_claim(office: &Office, key: &str) -> String {
    let procedure_id = complete_and_charge(
        &office.books.db,
        key,
        &office.books.chart_id,
        PROPHY_CODE,
        "8",
        None,
    );
    submitted_claim(
        &office.books.db,
        key,
        &office.books.chart_id,
        COVERAGE,
        &[&procedure_id],
    )
}

fn grace_claim(office: &Office) -> (String, String) {
    let db = &office.books.db;
    let (patient_id, person_id) = new_patient(db, "grace", "Grace", "Hopper");
    let chart_id = office_chart(db, &patient_id);
    execute(
        db,
        "UPDATE person SET birth_date = '1985-02-03', street = '2 New Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [person_id.as_str()],
    );
    add_coverage(&office.books, GRACE_COVERAGE, &chart_id, &person_id);
    let procedure_id = complete_and_charge(db, "grace", &chart_id, PROPHY_CODE, "9", None);
    let claim_id = submitted_claim(db, "grace", &chart_id, GRACE_COVERAGE, &[&procedure_id]);
    (patient_id, claim_id)
}

fn amount(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", cents.abs() / 100, cents.abs() % 100)
}

fn claim_segments(
    control: &str,
    status: &str,
    svcs: &[Svc],
    claim_level: &[(&str, &str, i64)],
) -> Vec<String> {
    let charge: i64 = svcs.iter().map(Svc::charge).sum::<i64>()
        + claim_level
            .iter()
            .map(|adjustment| adjustment.2)
            .sum::<i64>();
    let paid: i64 = svcs.iter().map(|svc| svc.paid).sum();
    let mut lines = vec![
        format!(
            "CLP*{control}*{status}*{}*{}***12*PAYER-{control}*11*1",
            amount(charge),
            amount(paid)
        ),
        "NM1*QC*1*LOVELACE*ADA****MI*MEM-1".to_string(),
    ];
    for (group, reason, cents) in claim_level {
        lines.push(format!("CAS*{group}*{reason}*{}", amount(*cents)));
    }
    for svc in svcs {
        lines.push(format!(
            "SVC*AD:{}*{}*{}**1",
            svc.code,
            amount(svc.charge()),
            amount(svc.paid)
        ));
        lines.push("DTM*472*20261028".to_string());
        for (group, reason, cents) in [("CO", "45", svc.co), ("PR", "2", svc.pr)] {
            if cents != 0 {
                lines.push(format!("CAS*{group}*{reason}*{}", amount(cents)));
            }
        }
        for (group, reason, cents) in &svc.other {
            lines.push(format!("CAS*{group}*{reason}*{}", amount(*cents)));
        }
        if let Some(allowed) = svc.allowed {
            lines.push(format!("AMT*B6*{}", amount(allowed)));
        }
        if let Some(remark) = svc.remark {
            lines.push(format!("LQ*HE*{remark}"));
        }
    }
    lines
}

fn set_body(trace: &str, total_cents: i64, claims: &[Vec<String>]) -> Vec<String> {
    let method = if total_cents == 0 { "NON" } else { "CHK" };
    let mut lines = vec![
        format!(
            "BPR*I*{}*C*{method}************20261120",
            amount(total_cents)
        ),
        format!("TRN*1*{trace}*1941234567"),
        "N1*PR*DELTA DENTAL*XV*99999".to_string(),
    ];
    for claim in claims {
        lines.extend(claim.iter().cloned());
    }
    lines
}

fn file_of(trace: &str, total_cents: i64, claims: &[Vec<String>]) -> String {
    x12(&[set_body(trace, total_cents, claims)])
}

fn single_claim_file(trace: &str, status: &str, svcs: &[Svc], control: &str) -> String {
    let paid: i64 = svcs.iter().map(|svc| svc.paid).sum();
    file_of(trace, paid, &[claim_segments(control, status, svcs, &[])])
}

fn import(office: &Office, text: &str) -> Imported {
    remittance_import::import_remittance(&office.books.db, &READER, text).unwrap()
}

fn only_outcome(imported: &Imported) -> &Outcome {
    assert_eq!(imported.remittances.len(), 1);
    assert_eq!(imported.remittances[0].proposals.len(), 1);
    &imported.remittances[0].proposals[0].outcome
}

fn by_hand(reason: &str) -> Outcome {
    Outcome::ByHand {
        reason: reason.to_string(),
    }
}

fn crown_file(office: &Office) -> String {
    text(CROWN, "\n").replace(CROWN_CLAIM_IN_SAMPLE, &office.claim_id)
}

fn eob_lines<'a>(
    proposal: &'a remittance_import::EobProposal,
    reasons: &'a [Vec<&'a str>],
) -> Vec<EobLine<'a>> {
    proposal
        .lines
        .iter()
        .zip(reasons)
        .map(|(line, reasons)| EobLine {
            procedure_id: &line.procedure_id,
            allowed_cents: line.allowed_cents,
            write_off_cents: line.write_off_cents,
            insurer_cents: line.paid_cents,
            patient_cents: line.patient_cents,
            open_cents: line.open_cents,
            reason_codes: reasons,
        })
        .collect()
}

fn post_proposal(
    office: &Office,
    proposal: &remittance_import::Proposal,
) -> prakari::claims::EobPosted {
    let Outcome::Eob(eob) = &proposal.outcome else {
        panic!("expected an EOB proposal, got {:?}", proposal.outcome);
    };
    let reasons: Vec<Vec<&str>> = eob
        .lines
        .iter()
        .map(|line| line.reason_codes.iter().map(String::as_str).collect())
        .collect();
    post_eob(
        &office.books.db,
        &request(&proposal.idempotency_key, "same-body"),
        &NewEob {
            claim_id: &eob.claim_id,
            office_id: &eob.office_id,
            payment: EobPayment::NewReceipt(eob.method),
            lines: &eob_lines(eob, &reasons),
        },
    )
    .unwrap()
}

fn status_of(db: &Db, claim_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT status FROM claim WHERE id = ?1",
            [claim_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn receivable_cents(db: &Db) -> i64 {
    count(
        db,
        "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) FROM journal_line line \
         JOIN account ON account.id = line.account_id WHERE account.role = 'accounts_receivable'",
    )
}

fn row_counts(db: &Db) -> Vec<(String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let rows = count(db, &format!("SELECT COUNT(*) FROM \"{name}\""));
            (name, rows)
        })
        .collect()
}

fn tables_that_gained_rows(before: &[(String, i64)], after: &[(String, i64)]) -> Vec<String> {
    before
        .iter()
        .zip(after)
        .filter(|(before, after)| before.1 != after.1)
        .map(|(_, after)| after.0.clone())
        .collect()
}

#[test]
fn an_835_for_the_crown_claim_proposes_335_00_written_off_732_50_paid_and_732_50_patient() {
    let office = office();
    let db = &office.books.db;
    let before = row_counts(db);
    let imported = import(&office, &crown_file(&office));
    let after = row_counts(db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        ["audit_event", "command", "domain_event", "inbox_message"]
    );
    assert_eq!(imported.remittances.len(), 1);
    let remittance = &imported.remittances[0];
    assert_eq!(
        (
            remittance.trace.as_str(),
            remittance.payer_id.as_str(),
            remittance.payer_name.as_str(),
            remittance.method,
            remittance.total_cents,
            remittance.paid_on,
        ),
        (
            "0004512788",
            "1941234567",
            "EXAMPLE DENTAL PLAN",
            PaymentMethod::Check,
            73_250,
            date("2026-11-20"),
        )
    );
    let proposal = &remittance.proposals[0];
    assert_eq!(
        (
            proposal.control_number.as_str(),
            proposal.idempotency_key.as_str(),
            proposal.patient_id.as_deref(),
            proposal.patient_name.as_str(),
        ),
        (
            office.claim_id.as_str(),
            "835:1941234567:0004512788:1",
            Some(office.books.patient_id.as_str()),
            "Ada Lovelace",
        )
    );
    let Outcome::Eob(eob) = &proposal.outcome else {
        panic!("expected an EOB proposal, got {:?}", proposal.outcome);
    };
    assert_eq!(
        (
            eob.claim_id.as_str(),
            eob.carrier.as_str(),
            eob.office_id.as_str(),
            eob.method
        ),
        (
            office.claim_id.as_str(),
            "Delta",
            PRAKARI_OFFICE,
            InsurerPaymentMethod::Check
        )
    );
    let lines: Vec<LineFigures> = eob
        .lines
        .iter()
        .map(|line| {
            (
                line.procedure_id.as_str(),
                line.code.as_str(),
                line.allowed_cents,
                line.write_off_cents,
                line.paid_cents,
                line.patient_cents,
                line.open_cents,
                line.reason_codes.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            (
                office.crown_id.as_str(),
                "D2740",
                118_000,
                27_000,
                59_000,
                59_000,
                0,
                vec!["CO-45", "PR-2"]
            ),
            (
                office.buildup_id.as_str(),
                "D2950",
                28_500,
                6_500,
                14_250,
                14_250,
                0,
                vec!["CO-45", "PR-2"]
            ),
        ]
    );
    assert_eq!(
        eob.lines
            .iter()
            .map(|line| line.write_off_cents)
            .sum::<i64>(),
        33_500
    );
    assert_eq!(status_of(db, &office.claim_id), "submitted");
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 0);
    let receivable_before = receivable_cents(db);
    let posted = post_proposal(&office, proposal);
    assert_eq!(
        (
            posted.write_off_cents,
            posted.paid_cents,
            posted.patient_cents
        ),
        (33_500, 73_250, 73_250)
    );
    assert_eq!(status_of(db, &office.claim_id), "closed");
    assert_eq!(receivable_cents(db), receivable_before - 33_500 - 73_250);
}

#[test]
fn the_same_file_imported_twice_proposes_the_same_keys_reuses_the_inbox_row_and_posts_once() {
    let office = office();
    let db = &office.books.db;
    let file = crown_file(&office);
    let first = import(&office, &file);
    let second = import(&office, &file);
    assert_eq!(first, second);
    let proposal = &first.remittances[0].proposals[0];
    assert_eq!(
        proposal.idempotency_key,
        format!("{TRACE_KEY_PREFIX}:0004512788:1")
    );
    let stored: (String, String, String, String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT source, external_id, kind, body, processed_command_id FROM inbox_message",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "file".to_string(),
            "1941234567:0004512788".to_string(),
            "835".to_string(),
            file.clone(),
            None
        )
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM inbox_message"), 1);
    post_proposal(&office, proposal);
    let receivable_after_first = receivable_cents(db);
    let replayed = post_proposal(&office, &second.remittances[0].proposals[0]);
    assert_eq!(replayed.paid_cents, 73_250);
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 1);
    assert_eq!(receivable_cents(db), receivable_after_first);
    let third = import(&office, &file);
    assert_eq!(
        only_outcome(&third),
        &by_hand("This claim is closed, so it is not waiting for the payer. Post it by hand.")
    );
}

#[test]
fn the_claims_of_one_remittance_get_keys_numbered_in_file_order_and_each_patient_is_audited_once() {
    let office = office();
    let db = &office.books.db;
    let second_claim = prophy_claim(&office, "second");
    let (grace_id, grace_claim_id) = grace_claim(&office);
    let claims = [
        claim_segments(
            &office.claim_id,
            "4",
            &[denied_svc("D2740", 145_000), denied_svc("D2950", 35_000)],
            &[],
        ),
        claim_segments(&second_claim, "4", &[denied_svc("D1110", 12_000)], &[]),
        claim_segments(&grace_claim_id, "4", &[denied_svc("D1110", 12_000)], &[]),
        claim_segments("NO-SUCH-CLAIM", "4", &[denied_svc("D1110", 12_000)], &[]),
    ];
    let before = count(
        db,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'import_remittance'",
    );
    let imported = import(&office, &file_of("TRACE-AUDIT", 0, &claims));
    let proposals = &imported.remittances[0].proposals;
    assert_eq!(
        proposals
            .iter()
            .map(|proposal| proposal.idempotency_key.as_str())
            .collect::<Vec<_>>(),
        vec![
            "835:1941234567:TRACE-AUDIT:1",
            "835:1941234567:TRACE-AUDIT:2",
            "835:1941234567:TRACE-AUDIT:3",
            "835:1941234567:TRACE-AUDIT:4",
        ]
    );
    assert_eq!(
        proposals
            .iter()
            .map(|proposal| proposal.patient_name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Ada Lovelace",
            "Ada Lovelace",
            "Grace Hopper",
            "ADA LOVELACE"
        ]
    );
    let mut audited: Vec<(Option<String>, String)> = db
        .conn()
        .prepare(
            "SELECT patient_id, outcome FROM audit_event WHERE action = 'import_remittance' \
             ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(audited.len() as i64, before + 3);
    audited.sort();
    let mut expected = vec![
        (None, "success".to_string()),
        (Some(grace_id), "success".to_string()),
        (Some(office.books.patient_id.clone()), "success".to_string()),
    ];
    expected.sort();
    assert_eq!(audited, expected);
}

#[test]
fn an_unmatched_claim_number_is_proposed_by_hand_naming_it_and_audits_no_patient() {
    let office = office();
    let db = &office.books.db;
    let before = row_counts(db);
    let imported = import(&office, &text(CROWN, "\n"));
    assert_eq!(
        tables_that_gained_rows(&before, &row_counts(db)),
        ["audit_event", "command", "domain_event", "inbox_message"]
    );
    let proposal = &imported.remittances[0].proposals[0];
    assert_eq!(
        proposal.outcome,
        by_hand("No claim matches 01JD3K7Q2M8X5V9R4T6W1Y0ZAB. Post it by hand.")
    );
    assert_eq!(
        (
            proposal.patient_id.as_deref(),
            proposal.patient_name.as_str()
        ),
        (None, "ELENA RIVERA")
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'import_remittance' AND patient_id IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM journal_entry WHERE command_id NOT IN (SELECT id FROM command WHERE operation = 'post_charge')"
        ),
        0
    );
}

struct Planned {
    office: Office,
    request_id: String,
    item_id: String,
}

fn planned_request() -> Planned {
    let office = office();
    let db = &office.books.db;
    let version_id = plans::save_plan_version(
        db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &office.books.chart_id,
            },
            label: "Option A",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let item_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let request_id = predeterminations::request_predetermination(
        db,
        &request("pre-request", "pre-request"),
        &NewPredeterminationRequest {
            patient_id: &office.books.patient_id,
            coverage_id: COVERAGE,
            plan_item_ids: &[&item_id],
            document_ids: &[],
            narrative: "Crown on 14",
        },
    )
    .unwrap();
    Planned {
        office,
        request_id,
        item_id,
    }
}

fn outstanding_requests(office: &Office) -> Vec<String> {
    catalog::run_report(
        &office.books.db,
        &READER,
        "predeterminations",
        &ReportRequest::default(),
    )
    .unwrap()
    .rows
    .into_iter()
    .map(|row| row.key)
    .collect()
}

#[test]
fn a_status_25_claim_proposes_a_predetermination_and_writes_no_journal_entry_claim_event_or_denial()
{
    let planned = planned_request();
    let office = &planned.office;
    let db = &office.books.db;
    let file = text(PREDETERMINATION, "\n").replace(REQUEST_IN_SAMPLE, &planned.request_id);
    let before = row_counts(db);
    let imported = import(office, &file);
    let after = row_counts(db);
    assert_eq!(
        tables_that_gained_rows(&before, &after),
        ["audit_event", "command", "domain_event", "inbox_message"]
    );
    let proposal = &imported.remittances[0].proposals[0];
    assert_eq!(
        proposal.patient_id.as_deref(),
        Some(office.books.patient_id.as_str())
    );
    let Outcome::Predetermination(predetermination) = &proposal.outcome else {
        panic!(
            "expected a predetermination proposal, got {:?}",
            proposal.outcome
        );
    };
    assert_eq!(
        (
            predetermination.request_id.as_str(),
            predetermination.coverage_id.as_str(),
            predetermination.plan_item_ids.clone(),
            predetermination.number.as_str(),
            predetermination.approved_cents,
        ),
        (
            planned.request_id.as_str(),
            COVERAGE,
            vec![planned.item_id.clone()],
            "PTE2026322000042",
            73_250,
        )
    );
    assert_eq!(status_of(db, &office.claim_id), "submitted");
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM claim WHERE payer_refusal IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        outstanding_requests(office),
        vec![planned.request_id.clone()]
    );
    predeterminations::record_predetermination_answering(
        db,
        &request(&proposal.idempotency_key, "same-body"),
        &NewPredetermination {
            patient_id: &office.books.patient_id,
            coverage_id: &predetermination.coverage_id,
            plan_item_ids: &[&planned.item_id],
            number: &predetermination.number,
            approved_cents: predetermination.approved_cents,
            expires_on: date("2027-05-11"),
        },
        Some(&predetermination.request_id),
    )
    .unwrap();
    assert_eq!(outstanding_requests(office), Vec::<String>::new());
    let again = import(office, &file);
    assert_eq!(
        only_outcome(&again),
        &by_hand("This predetermination request already has its answer recorded.")
    );
}

#[test]
fn a_zero_paid_contractual_line_is_left_open_never_written_off_and_the_route_takes_the_proposal() {
    let office = office();
    let db = &office.books.db;
    let imported = import(
        &office,
        &single_claim_file(
            "TRACE-ZERO",
            "1",
            &[crown_svc(), denied_svc("D2950", 35_000)],
            &office.claim_id,
        ),
    );
    let proposal = &imported.remittances[0].proposals[0];
    let Outcome::Eob(eob) = &proposal.outcome else {
        panic!("expected an EOB proposal, got {:?}", proposal.outcome);
    };
    let denied = &eob.lines[1];
    assert_eq!(
        (
            denied.code.as_str(),
            denied.write_off_cents,
            denied.paid_cents,
            denied.patient_cents,
            denied.open_cents,
            denied.reason_codes.clone()
        ),
        ("D2950", 0, 0, 0, 35_000, vec!["CO-45".to_string()])
    );
    post_proposal(&office, proposal);
    assert_eq!(status_of(db, &office.claim_id), "adjudicated");
    let again = import(
        &office,
        &single_claim_file(
            "TRACE-ZERO",
            "1",
            &[crown_svc(), denied_svc("D2950", 35_000)],
            &office.claim_id,
        ),
    );
    assert_eq!(
        only_outcome(&again),
        &by_hand("This claim is adjudicated, so it is not waiting for the payer. Post it by hand.")
    );
    assert_eq!(
        count(
            db,
            &format!(
                "SELECT COALESCE(SUM(line.debit_cents), 0) FROM journal_line line \
                 JOIN account ON account.id = line.account_id \
                 WHERE account.role = 'contractual_write_off' AND line.procedure_id = '{}'",
                office.buildup_id
            )
        ),
        0
    );
}

fn crowns_claim(office: &Office) -> String {
    let first = complete_and_charge(
        &office.books.db,
        "crown-8",
        &office.books.chart_id,
        CODE,
        "3",
        None,
    );
    let second = complete_and_charge(
        &office.books.db,
        "crown-9",
        &office.books.chart_id,
        CODE,
        "4",
        None,
    );
    submitted_claim(
        &office.books.db,
        "crowns",
        &office.books.chart_id,
        COVERAGE,
        &[&first, &second],
    )
}

#[test]
fn two_claim_lines_with_one_code_take_identical_remittance_lines_and_go_by_hand_when_the_lines_differ()
 {
    let office = office();
    let claim_id = crowns_claim(&office);
    let same = [crown_svc(), crown_svc()];
    let imported = import(
        &office,
        &single_claim_file("TRACE-SAME", "1", &same, &claim_id),
    );
    let Outcome::Eob(eob) = only_outcome(&imported) else {
        panic!("expected an EOB proposal for identical lines");
    };
    assert_eq!(
        eob.lines
            .iter()
            .map(|line| (
                line.code.as_str(),
                line.allowed_cents,
                line.write_off_cents,
                line.paid_cents,
                line.patient_cents,
                line.open_cents
            ))
            .collect::<Vec<_>>(),
        vec![("D2740", 118_000, 27_000, 59_000, 59_000, 0); 2]
    );
    assert_ne!(eob.lines[0].procedure_id, eob.lines[1].procedure_id);
    let sentence = by_hand(
        "The claim has 2 lines coded D2740 and the remittance does not say which is which. Post it by hand.",
    );
    let different = [
        crown_svc(),
        svc("D2740", 50_000, 27_000, 68_000, Some(118_000)),
    ];
    let imported = import(
        &office,
        &single_claim_file("TRACE-DIFF", "1", &different, &claim_id),
    );
    assert_eq!(only_outcome(&imported), &sentence);
    let one_line = [svc("D2740", 118_000, 54_000, 118_000, Some(236_000))];
    let imported = import(
        &office,
        &single_claim_file("TRACE-ONE", "1", &one_line, &claim_id),
    );
    assert_eq!(only_outcome(&imported), &sentence);
}

#[test]
fn a_remittance_the_claim_cannot_take_is_proposed_by_hand_with_the_reason() {
    let office = office();
    let claim = office.claim_id.as_str();
    let normal = || vec![crown_svc(), buildup_svc()];
    let with_extra_code = || {
        let mut svcs = normal();
        svcs.push(svc("D9999", 1_000, 0, 0, None));
        svcs
    };
    let over_fee = || vec![svc("D2740", 150_000, 0, 0, None), buildup_svc()];
    let negative = || {
        vec![
            crown_svc(),
            svc("D2950", 14_250, 7_500, -1_000, Some(28_500)),
        ]
    };
    let rows: Vec<(&str, String, &str)> = vec![
        (
            "claim-level adjustment",
            file_of(
                "R1",
                73_250,
                &[claim_segments(claim, "1", &normal(), &[("OA", "23", 500)])],
            ),
            "The payer adjusted this claim as a whole (OA-23 $5.00). Post it by hand.",
        ),
        (
            "bundled line",
            single_claim_file("R2", "1", &[crown_svc()], claim),
            "D2950 is not on the remittance, so the payer may have bundled it. Post it by hand.",
        ),
        (
            "code not on the claim",
            single_claim_file("R3", "1", &with_extra_code(), claim),
            "The remittance pays D9999, which is not on this claim. Post it by hand.",
        ),
        (
            "paid above the fee",
            single_claim_file("R4", "1", &over_fee(), claim),
            "D2740: the payer's amounts add up to more than the $1450.00 fee. Post it by hand.",
        ),
        (
            "negative amount",
            single_claim_file("R5", "1", &negative(), claim),
            "The remittance has a negative amount on this claim. Post it by hand.",
        ),
        (
            "forwarded",
            single_claim_file("R6", "23", &normal(), claim),
            "The payer forwarded this claim to another payer. Post it by hand.",
        ),
        (
            "unknown status",
            single_claim_file("R7", "7", &normal(), claim),
            "The payer sent claim status 7. Post it by hand.",
        ),
        (
            "no services",
            file_of(
                "R8",
                10_000,
                &[vec![
                    format!("CLP*{claim}*1*100*100***X"),
                    "NM1*QC*1*LOVELACE*ADA****MI*MEM-1".to_string(),
                ]],
            ),
            "The remittance lists no services for this claim. Post it by hand.",
        ),
    ];
    for (name, file, reason) in rows {
        let imported = import(&office, &file);
        assert_eq!(only_outcome(&imported), &by_hand(reason), "{name}");
    }
}

#[test]
fn only_contractual_amounts_are_written_off_and_only_patient_responsibility_is_the_patient_share() {
    let office = office();
    let mut crown = svc("D2740", 59_000, 27_000, 49_000, None);
    crown.other = vec![("OA", "23", 5_000), ("PI", "100", 5_000)];
    let file = single_claim_file(
        "TRACE-OTHER",
        "1",
        &[crown, buildup_svc()],
        &office.claim_id,
    )
    .replace("*CHK*", "*ACH*");
    let imported = import(&office, &file);
    let Outcome::Eob(eob) = only_outcome(&imported) else {
        panic!("expected an EOB proposal");
    };
    assert_eq!(eob.method, InsurerPaymentMethod::Eft);
    let line = &eob.lines[0];
    assert_eq!(
        (
            line.allowed_cents,
            line.write_off_cents,
            line.paid_cents,
            line.patient_cents,
            line.open_cents,
            line.reason_codes.clone()
        ),
        (
            108_000,
            27_000,
            59_000,
            49_000,
            10_000,
            vec![
                "CO-45".to_string(),
                "PR-2".to_string(),
                "OA-23".to_string(),
                "PI-100".to_string()
            ]
        )
    );
}

#[test]
fn a_claim_applied_wholly_to_the_deductible_is_an_eob_with_the_patient_share_not_a_denial() {
    let office = office();
    let file = single_claim_file(
        "TRACE-DEDUCTIBLE",
        "2",
        &[
            svc("D2740", 0, 0, 145_000, None),
            svc("D2950", 0, 0, 35_000, None),
        ],
        &office.claim_id,
    );
    let imported = import(&office, &file);
    let Outcome::Eob(eob) = only_outcome(&imported) else {
        panic!("expected an EOB proposal");
    };
    assert_eq!(
        eob.lines
            .iter()
            .map(|line| (
                line.allowed_cents,
                line.write_off_cents,
                line.paid_cents,
                line.patient_cents,
                line.open_cents
            ))
            .collect::<Vec<_>>(),
        vec![(145_000, 0, 0, 145_000, 0), (35_000, 0, 0, 35_000, 0)]
    );
}

const CHICAGO_HOLDER: &str = "01JA0000000000000000000870";
const DENVER_HOLDER: &str = "01JA0000000000000000000871";
const SPLIT_HOLDER: &str = "01JA0000000000000000000872";
const MIRROR_HOLDER: &str = "01JA0000000000000000000873";

fn grant_at(db: &Db, user_id: &str, permission: Permission, office_id: &str) {
    let role = format!("role-{user_id}-{}", permission.as_str());
    create_role(db, &role, &role, &[permission]);
    assign_role(db, user_id, &role, Some(office_id));
}

fn holder_at(db: &Db, user_id: &str, office_id: &str) {
    insert_user(db, user_id, user_id);
    grant_at(db, user_id, Permission::ClaimAdjudicate, office_id);
    grant_at(db, user_id, Permission::ClaimPostPayment, office_id);
}

fn proposals_as(office: &Office, user_id: &str, file: &str) -> String {
    let imported =
        remittance_import::import_remittance(&office.books.db, &Reader { user_id }, file).unwrap();
    format!("{:?}", imported.remittances[0].proposals)
}

fn patient_audits(db: &Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'import_remittance' AND patient_id IS NOT NULL",
    )
}

#[test]
fn a_claim_or_request_at_an_office_the_reader_lacks_is_answered_like_an_unknown_number_and_audits_no_patient()
 {
    let planned = planned_request();
    let office = &planned.office;
    let db = &office.books.db;
    insert_prakari_chicago_office(db);
    holder_at(db, CHICAGO_HOLDER, PRAKARI_CHICAGO_OFFICE);
    holder_at(db, DENVER_HOLDER, PRAKARI_OFFICE);
    insert_user(db, SPLIT_HOLDER, SPLIT_HOLDER);
    grant_at(
        db,
        SPLIT_HOLDER,
        Permission::ClaimAdjudicate,
        PRAKARI_OFFICE,
    );
    grant_at(
        db,
        SPLIT_HOLDER,
        Permission::ClaimPostPayment,
        PRAKARI_CHICAGO_OFFICE,
    );
    insert_user(db, MIRROR_HOLDER, MIRROR_HOLDER);
    grant_at(
        db,
        MIRROR_HOLDER,
        Permission::ClaimPostPayment,
        PRAKARI_OFFICE,
    );
    grant_at(
        db,
        MIRROR_HOLDER,
        Permission::ClaimAdjudicate,
        PRAKARI_CHICAGO_OFFICE,
    );
    let denver_crown =
        complete_and_charge(db, "span-crown", &office.books.chart_id, CODE, "5", None);
    let chicago_prophy = complete_and_charge_at(
        db,
        "span-prophy",
        &office.books.chart_id,
        PROPHY_CODE,
        "6",
        None,
        PRAKARI_CHICAGO_OFFICE,
    );
    let spanning = submitted_claim(
        db,
        "span",
        &office.books.chart_id,
        COVERAGE,
        &[&denver_crown, &chicago_prophy],
    );
    let claim_file = |id: &str| text(CROWN, "\n").replace(CROWN_CLAIM_IN_SAMPLE, id);
    let request_file = text(PREDETERMINATION, "\n").replace(REQUEST_IN_SAMPLE, &planned.request_id);
    let cases = [
        (
            CHICAGO_HOLDER,
            claim_file(&office.claim_id),
            office.claim_id.clone(),
            CROWN_CLAIM_IN_SAMPLE,
        ),
        (
            CHICAGO_HOLDER,
            request_file.clone(),
            planned.request_id.clone(),
            REQUEST_IN_SAMPLE,
        ),
        (
            DENVER_HOLDER,
            claim_file(&spanning),
            spanning.clone(),
            CROWN_CLAIM_IN_SAMPLE,
        ),
        (
            SPLIT_HOLDER,
            claim_file(&office.claim_id),
            office.claim_id.clone(),
            CROWN_CLAIM_IN_SAMPLE,
        ),
        (
            SPLIT_HOLDER,
            request_file.clone(),
            planned.request_id.clone(),
            REQUEST_IN_SAMPLE,
        ),
        (
            CHICAGO_HOLDER,
            claim_file(&spanning),
            spanning.clone(),
            CROWN_CLAIM_IN_SAMPLE,
        ),
        (
            MIRROR_HOLDER,
            claim_file(&office.claim_id),
            office.claim_id.clone(),
            CROWN_CLAIM_IN_SAMPLE,
        ),
        (
            MIRROR_HOLDER,
            request_file.clone(),
            planned.request_id.clone(),
            REQUEST_IN_SAMPLE,
        ),
    ];
    for (reader, file, real_id, unknown_id) in &cases {
        let unknown_file = file.replace(real_id.as_str(), unknown_id);
        let outsider = proposals_as(office, reader, file).replace(real_id.as_str(), "ID");
        let unknown = proposals_as(office, reader, &unknown_file).replace(unknown_id, "ID");
        assert_eq!(outsider, unknown);
        assert!(outsider.contains("ByHand"));
        assert!(!outsider.contains("Ada Lovelace"));
    }
    assert_eq!(patient_audits(db), 0);
    let local = proposals_as(office, DENVER_HOLDER, &claim_file(&office.claim_id));
    assert!(local.contains("Eob"));
    assert_eq!(patient_audits(db), 1);
}

#[test]
fn two_transaction_sets_with_one_trace_number_get_distinct_keys_and_both_post_and_a_reimport_keeps_them()
 {
    let office = office();
    let db = &office.books.db;
    let prophy = prophy_claim(&office, "second");
    let first = set_body(
        "TRACE-TWICE",
        73_250,
        &[claim_segments(
            &office.claim_id,
            "1",
            &[crown_svc(), buildup_svc()],
            &[],
        )],
    );
    let second = set_body(
        "TRACE-TWICE",
        9_600,
        &[claim_segments(
            &prophy,
            "1",
            &[svc("D1110", 9_600, 2_400, 0, Some(9_600))],
            &[],
        )],
    );
    let file = x12(&[first, second]);
    let imported = import(&office, &file);
    let proposals: Vec<_> = imported
        .remittances
        .iter()
        .flat_map(|remittance| remittance.proposals.iter())
        .collect();
    assert_eq!(
        proposals
            .iter()
            .map(|proposal| proposal.idempotency_key.as_str())
            .collect::<Vec<_>>(),
        vec![
            "835:1941234567:TRACE-TWICE:1",
            "835:1941234567:TRACE-TWICE:2"
        ]
    );
    assert_eq!(import(&office, &file), imported);
    for proposal in proposals {
        post_proposal(&office, proposal);
    }
    assert_eq!(count(db, "SELECT COUNT(*) FROM receipt"), 2);
    assert_eq!(status_of(db, &office.claim_id), "closed");
    assert_eq!(status_of(db, &prophy), "closed");
}
