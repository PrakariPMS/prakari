use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, EobLine, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, ColumnKind, Report, ReportError, ReportRequest,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const DELTA: &str = "01JA0000000000000000000410";
const DELTA_PLAN: &str = "01JA0000000000000000000411";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000412";
const AETNA: &str = "01JA0000000000000000000413";
const AETNA_PLAN: &str = "01JA0000000000000000000414";
const AETNA_SCHEDULE: &str = "01JA0000000000000000000415";
const NORTH_ONLY: &str = "01JA0000000000000000000491";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000492";

fn denver_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn set_day(books: &mut Books, year: i32, month: u32, day: u32) {
    books
        .db
        .set_clock(Clock::Fixed(denver_noon(year, month, day)));
}

fn setup_books() -> Books {
    let mut books = books();
    set_day(&mut books, 2026, 11, 15);
    file_billing_identifiers(&books.db);
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta Dental",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
        50,
    );
    add_carrier_and_plan(
        &books,
        AETNA,
        "Aetna Dental",
        AETNA_PLAN,
        "Aetna PPO",
        AETNA_SCHEDULE,
        80,
    );
    books
}

fn add_carrier_and_plan(
    books: &Books,
    carrier_id: &str,
    carrier_name: &str,
    plan_id: &str,
    plan_name: &str,
    schedule_id: &str,
    coinsurance_percent: i64,
) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [carrier_id, PRAKARI_PRACTICE, carrier_name],
    );
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [schedule_id, PRAKARI_PRACTICE, plan_name],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'amount', 0, 'percent', ?6, 'unlimited')",
        rusqlite::params![
            plan_id,
            PRAKARI_PRACTICE,
            carrier_id,
            plan_name,
            schedule_id,
            coinsurance_percent,
        ],
    );
}

fn insured_patient(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    office_id: &str,
    plan_id: &str,
) -> (String, String, String) {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    if office_id != NORTH {
        execute(
            &books.db,
            "UPDATE patient SET home_office_id = ?1 WHERE id = ?2",
            [office_id, &patient_id],
        );
    }
    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let coverage_id = format!("01JA000000000000COV{key}");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-1001', 'primary', '2020-01-01')",
        [&coverage_id, &chart_id, plan_id, &person_id],
    );
    (patient_id, chart_id, coverage_id)
}

struct ClaimFixture<'a> {
    key: &'a str,
    chart_id: &'a str,
    coverage_id: &'a str,
    office_id: &'a str,
    day: (i32, u32, u32),
    fee_cents: i64,
    allowed_schedule_id: &'a str,
    allowed_cents: i64,
}

fn create_and_submit_claim(books: &mut Books, fixture: &ClaimFixture<'_>) -> (String, String) {
    let (year, month, day) = fixture.day;
    let key = fixture.key;
    set_day(books, year, month, day);
    set_practice_fee(&books.db, fixture.fee_cents);
    execute(
        &books.db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [fixture.allowed_schedule_id, CODE],
    );
    insert_fee(
        &books.db,
        fixture.allowed_schedule_id,
        CODE,
        Some(fixture.allowed_cents),
    );
    let on = format!("{year:04}-{month:02}-{day:02}");
    let proc_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-proc"), "hash"),
        &CompletedProcedure {
            chart_id: fixture.chart_id,
            procedure_code_id: CODE,
            service_date: date(&on),
            provider_id: PRAKARI_PROVIDER,
            office_id: fixture.office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &proc_id,
    )
    .unwrap();
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-create"), "hash"),
        &NewClaim {
            chart_id: fixture.chart_id,
            coverage_id: fixture.coverage_id,
            procedure_ids: &[&proc_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    (claim_id, proc_id)
}

fn run(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, "outstanding_claims", request)
}

fn definition_text<'a>(report: &'a Report, term: &str) -> &'a str {
    report
        .definitions
        .iter()
        .find(|def| def.term == term)
        .unwrap_or_else(|| panic!("missing definition {term}"))
        .text
        .as_str()
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

#[test]
fn buckets_carriers_worklist_and_drills_reconcile_to_the_cent_and_flag_stalled_45_days() {
    let mut books = setup_books();

    // Claim 1: 10 days old (Nov 5 -> Nov 15), Submitted, Delta, $33.33 fee / $33.33 allowed at 50% => $16.67 insurer
    let (p1, c1, cov1) = insured_patient(&books, "p1", "Ada", "Fresh", NORTH, DELTA_PLAN);
    let (cl1, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl1",
            chart_id: &c1,
            coverage_id: &cov1,
            office_id: NORTH,
            day: (2026, 11, 5),
            fee_cents: 3_333,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 3_333,
        },
    );

    // Claim 2: 44 days old (Oct 2 -> Nov 15), Submitted (NOT stalled at 44d), Delta, $200.00 at 50% => $100.00
    let (p2, c2, cov2) = insured_patient(&books, "p2", "Ben", "NotStalled", NORTH, DELTA_PLAN);
    let (cl2, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl2",
            chart_id: &c2,
            coverage_id: &cov2,
            office_id: NORTH,
            day: (2026, 10, 2),
            fee_cents: 20_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 20_000,
        },
    );

    // Claim 3: 45 days old (Oct 1 -> Nov 15), Rejected (STALLED at 45d!), Aetna, $150.00 at 80% => $120.00
    let (p3, c3, cov3) = insured_patient(&books, "p3", "Cara", "Stalled45", NORTH, AETNA_PLAN);
    let (cl3, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl3",
            chart_id: &c3,
            coverage_id: &cov3,
            office_id: NORTH,
            day: (2026, 10, 1),
            fee_cents: 15_000,
            allowed_schedule_id: AETNA_SCHEDULE,
            allowed_cents: 15_000,
        },
    );
    claims::reject_claim(
        &books.db,
        &request("cl3-rej", "hash"),
        &cl3,
        "R10",
        "Missing tooth number",
    )
    .unwrap();

    // Claim 4: 75 days old (Sep 1 -> Nov 15), Denied (STALLED), Aetna, $400.00 at 80% => $320.00
    let (p4, c4, cov4) = insured_patient(&books, "p4", "Dan", "Denied75", NORTH, AETNA_PLAN);
    let (cl4, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl4",
            chart_id: &c4,
            coverage_id: &cov4,
            office_id: NORTH,
            day: (2026, 9, 1),
            fee_cents: 40_000,
            allowed_schedule_id: AETNA_SCHEDULE,
            allowed_cents: 40_000,
        },
    );
    claims::deny_claim(
        &books.db,
        &request("cl4-den", "hash"),
        &cl4,
        "D20",
        "Frequency limit",
        date("2026-12-01"),
    )
    .unwrap();

    // Claim 5: 100 days old (Aug 7 -> Nov 15), Submitted (STALLED 90+), Delta, $500.00 at 50% => $250.00
    let (p5, c5, cov5) = insured_patient(&books, "p5", "Eva", "Old90Plus", NORTH, DELTA_PLAN);
    let (cl5, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl5",
            chart_id: &c5,
            coverage_id: &cov5,
            office_id: NORTH,
            day: (2026, 8, 7),
            fee_cents: 50_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 50_000,
        },
    );

    // Non-outstanding claims that MUST NOT appear in open claims:
    // Draft (Created) claim — appears in aged_unbilled, NOT outstanding_claims.
    let (_p6, c6, cov6) = insured_patient(&books, "p6", "Fay", "DraftOnly", NORTH, DELTA_PLAN);
    set_day(&mut books, 2026, 11, 10);
    set_practice_fee(&books.db, 10_000);
    let draft_proc = clinical::complete_procedure(
        &books.db,
        &request("draft-proc", "hash"),
        &CompletedProcedure {
            chart_id: &c6,
            procedure_code_id: CODE,
            service_date: date("2026-11-10"),
            provider_id: PRAKARI_PROVIDER,
            office_id: NORTH,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("draft-charge", "hash"), &draft_proc).unwrap();
    claims::create_claim(
        &books.db,
        &request("draft-claim", "hash"),
        &NewClaim {
            chart_id: &c6,
            coverage_id: &cov6,
            procedure_ids: &[&draft_proc],
        },
    )
    .unwrap();

    // Adjudicated & closed claim — MUST NOT appear in open claims.
    let (_p7, c7, cov7) = insured_patient(&books, "p7", "Gus", "PaidClean", NORTH, DELTA_PLAN);
    let (cl7, proc7) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "cl7",
            chart_id: &c7,
            coverage_id: &cov7,
            office_id: NORTH,
            day: (2026, 11, 1),
            fee_cents: 12_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 12_000,
        },
    );
    claims::adjudicate_claim(
        &books.db,
        &request("cl7-adj", "hash"),
        &cl7,
        &[EobLine {
            procedure_id: &proc7,
            allowed_cents: 12_000,
            write_off_cents: 0,
            insurer_cents: 6_000,
            patient_cents: 6_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();

    set_day(&mut books, 2026, 11, 15);

    // Non-overlapping scope check: draft_proc is in aged_unbilled; cl1..cl5 are NOT in aged_unbilled.
    let unbilled = catalog::run_report(
        &books.db,
        &READER,
        "aged_unbilled",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(unbilled.rows.len(), 1);
    assert_eq!(unbilled.rows[0].key, draft_proc);

    // Default bucket view
    let by_bucket = run(&books, &READER, &ReportRequest::default()).unwrap();
    assert_eq!(by_bucket.name, "outstanding_claims");
    assert!(!by_bucket.drilled);
    assert_eq!(by_bucket.totals_drill.as_deref(), Some("all"));
    assert_eq!(by_bucket.rows.len(), 4);

    // 0-30: cl1 (10d, not stalled, billed 3333, open 1667)
    assert_eq!(by_bucket.rows[0].key, "0-30");
    assert_eq!(by_bucket.rows[0].drill.as_deref(), Some("bucket:0-30"));
    assert_eq!(
        by_bucket.rows[0].cells,
        vec![
            Cell::Text("0-30 days".to_string()),
            Cell::Number(1),
            Cell::Number(0),
            Cell::Number(3_333),
            Cell::Number(1_667),
        ]
    );
    // 31-60: cl2 (44d, not stalled, 20000 / 10000) + cl3 (45d, stalled, 15000 / 12000)
    assert_eq!(by_bucket.rows[1].key, "31-60");
    assert_eq!(by_bucket.rows[1].drill.as_deref(), Some("bucket:31-60"));
    assert_eq!(
        by_bucket.rows[1].cells,
        vec![
            Cell::Text("31-60 days".to_string()),
            Cell::Number(2),
            Cell::Number(1),
            Cell::Number(35_000),
            Cell::Number(22_000),
        ]
    );
    // 61-90: cl4 (75d, stalled, 40000 / 32000)
    assert_eq!(by_bucket.rows[2].key, "61-90");
    assert_eq!(
        by_bucket.rows[2].cells,
        vec![
            Cell::Text("61-90 days".to_string()),
            Cell::Number(1),
            Cell::Number(1),
            Cell::Number(40_000),
            Cell::Number(32_000),
        ]
    );
    // 90+: cl5 (100d, stalled, 50000 / 25000)
    assert_eq!(by_bucket.rows[3].key, "90+");
    assert_eq!(
        by_bucket.rows[3].cells,
        vec![
            Cell::Text("90+ days".to_string()),
            Cell::Number(1),
            Cell::Number(1),
            Cell::Number(50_000),
            Cell::Number(25_000),
        ]
    );
    // Totals: 5 claims, 3 stalled, 128333 billed, 80667 open insurance
    assert_eq!(
        by_bucket.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(5),
            Cell::Number(3),
            Cell::Number(128_333),
            Cell::Number(80_667),
        ])
    );

    // Carrier view: ordered by open_insurance desc (Aetna 44000 > Delta 36667)
    let by_carrier = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("carrier".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        by_carrier.filters,
        vec![AppliedFilter {
            name: "group_by".to_string(),
            value: "carrier".to_string(),
            label: "By carrier".to_string(),
        }]
    );
    assert_eq!(by_carrier.rows.len(), 2);
    assert_eq!(by_carrier.rows[0].key, AETNA);
    assert_eq!(
        by_carrier.rows[0].drill.as_deref(),
        Some(format!("carrier:{AETNA}").as_str())
    );
    assert_eq!(
        by_carrier.rows[0].cells,
        vec![
            Cell::Text("Aetna Dental".to_string()),
            Cell::Number(2),
            Cell::Number(2),
            Cell::Number(55_000),
            Cell::Number(44_000),
        ]
    );
    assert_eq!(by_carrier.rows[1].key, DELTA);
    assert_eq!(
        by_carrier.rows[1].cells,
        vec![
            Cell::Text("Delta Dental".to_string()),
            Cell::Number(3),
            Cell::Number(1),
            Cell::Number(73_333),
            Cell::Number(36_667),
        ]
    );
    assert_eq!(by_carrier.totals, by_bucket.totals);

    // Worklist view: individual open claims ordered oldest first
    let worklist = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("worklist".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(!worklist.drilled);
    assert_eq!(worklist.totals_drill, None);
    assert!(worklist.columns[0].phi);
    assert_eq!(worklist.columns[0].key, "patient");
    assert_eq!(
        worklist
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        vec![
            cl5.as_str(),
            cl4.as_str(),
            cl3.as_str(),
            cl2.as_str(),
            cl1.as_str()
        ]
    );
    assert_eq!(
        worklist
            .rows
            .iter()
            .map(|r| r.patient_id.as_deref())
            .collect::<Vec<_>>(),
        vec![
            Some(p5.as_str()),
            Some(p4.as_str()),
            Some(p3.as_str()),
            Some(p2.as_str()),
            Some(p1.as_str()),
        ]
    );
    // Check stalled flag boundary: cl3 (45d) = "Yes", cl2 (44d) = "No"
    assert_eq!(worklist.rows[2].cells[3], Cell::Number(45));
    assert_eq!(worklist.rows[2].cells[4], Cell::Text("Yes".to_string()));
    assert_eq!(
        worklist.rows[2].cells[5],
        Cell::Text("Rejected".to_string())
    );
    assert_eq!(worklist.rows[3].cells[3], Cell::Number(44));
    assert_eq!(worklist.rows[3].cells[4], Cell::Text("No".to_string()));
    assert_eq!(
        worklist.rows[3].cells[5],
        Cell::Text("Submitted".to_string())
    );
    assert_eq!(
        worklist.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(128_333),
            Cell::Number(80_667),
        ])
    );

    // Drill-down: bucket:31-60 ties to parent row to the exact cent
    let drill_31_60 = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("bucket:31-60".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(drill_31_60.drilled);
    assert_eq!(drill_31_60.title, "Outstanding claims · 31-60 days");
    assert_eq!(drill_31_60.rows.len(), 2);
    assert_eq!(drill_31_60.rows[0].key, cl3);
    assert_eq!(drill_31_60.rows[1].key, cl2);
    assert_eq!(
        drill_31_60.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(35_000),
            Cell::Number(22_000),
        ])
    );

    // Drill-down: carrier:AETNA ties to carrier row
    let drill_aetna = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some(format!("carrier:{AETNA}")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(drill_aetna.drilled);
    assert_eq!(drill_aetna.title, "Outstanding claims · Aetna Dental");
    assert_eq!(drill_aetna.rows.len(), 2);
    assert_eq!(
        drill_aetna.totals.as_ref().unwrap()[6],
        Cell::Number(55_000)
    );
    assert_eq!(
        drill_aetna.totals.as_ref().unwrap()[7],
        Cell::Number(44_000)
    );

    // Drill-down: all ties to totals and writes per-patient claim read audit rows
    let drill_all = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(drill_all.drilled);
    assert_eq!(drill_all.rows.len(), 5);
    assert_eq!(drill_all.totals, worklist.totals);
    let audit_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(DISTINCT patient_id) FROM audit_event \
             WHERE action = 'outstanding_claims' AND target_table = 'claim' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 5);
}

#[test]
fn clean_claim_rate_and_first_pass_rejection_ratio_come_from_immutable_claim_events() {
    let mut books = setup_books();

    // 1. Cleanly adjudicated claim (submitted Oct 5, adjudicated Oct 10) -> clean!
    let (_p1, c1, cov1) = insured_patient(&books, "r1", "Ana", "Clean", NORTH, DELTA_PLAN);
    let (cl1, proc1) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "r1",
            chart_id: &c1,
            coverage_id: &cov1,
            office_id: NORTH,
            day: (2026, 10, 5),
            fee_cents: 10_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 10_000,
        },
    );
    set_day(&mut books, 2026, 10, 10);
    claims::adjudicate_claim(
        &books.db,
        &request("r1-adj", "hash"),
        &cl1,
        &[EobLine {
            procedure_id: &proc1,
            allowed_cents: 10_000,
            write_off_cents: 0,
            insurer_cents: 5_000,
            patient_cents: 5_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();

    // 2. Denied then appealed and adjudicated (submitted Oct 6, denied Oct 8, adjudicated Oct 15)
    // MUST NOT count as clean (prior denial event in chart_event!), MUST count in first-pass rejection ratio!
    let (_p2, c2, cov2) = insured_patient(&books, "r2", "Bo", "Appealed", NORTH, DELTA_PLAN);
    let (cl2, proc2) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "r2",
            chart_id: &c2,
            coverage_id: &cov2,
            office_id: NORTH,
            day: (2026, 10, 6),
            fee_cents: 10_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 10_000,
        },
    );
    set_day(&mut books, 2026, 10, 8);
    claims::deny_claim(
        &books.db,
        &request("r2-den", "hash"),
        &cl2,
        "D1",
        "Need x-ray",
        date("2026-11-08"),
    )
    .unwrap();
    set_day(&mut books, 2026, 10, 15);
    claims::adjudicate_claim(
        &books.db,
        &request("r2-adj", "hash"),
        &cl2,
        &[EobLine {
            procedure_id: &proc2,
            allowed_cents: 10_000,
            write_off_cents: 0,
            insurer_cents: 5_000,
            patient_cents: 5_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();

    // 3. Rejected claim (submitted Oct 7, rejected Oct 9, then closed Oct 12)
    // Still counts in first-pass rejection ratio even after closing because chart_event is immutable!
    let (_p3, c3, cov3) = insured_patient(&books, "r3", "Cy", "Rejected", NORTH, DELTA_PLAN);
    let (cl3, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "r3",
            chart_id: &c3,
            coverage_id: &cov3,
            office_id: NORTH,
            day: (2026, 10, 7),
            fee_cents: 10_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 10_000,
        },
    );
    set_day(&mut books, 2026, 10, 9);
    claims::reject_claim(
        &books.db,
        &request("r3-rej", "hash"),
        &cl3,
        "R1",
        "Bad subscriber id",
    )
    .unwrap();
    set_day(&mut books, 2026, 10, 12);
    claims::close_claim(&books.db, &request("r3-close", "hash"), &cl3).unwrap();

    // 4. Claim submitted outside the October window (Sep 20) — excluded from October rates!
    let (_p4, c4, cov4) = insured_patient(&books, "r4", "Dee", "SeptClaim", NORTH, DELTA_PLAN);
    create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "r4",
            chart_id: &c4,
            coverage_id: &cov4,
            office_id: NORTH,
            day: (2026, 9, 20),
            fee_cents: 10_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 10_000,
        },
    );

    set_day(&mut books, 2026, 11, 15);
    let oct_report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            ..ReportRequest::default()
        },
    )
    .unwrap();

    // 1 clean / 3 submitted = 33.3%
    let clean_text = definition_text(&oct_report, "Clean Claim Rate");
    assert!(
        clean_text.starts_with("33.3% (1 of 3 claims submitted"),
        "unexpected Clean Claim Rate: {clean_text}"
    );
    // 2 refused (1 rejected, 1 denied) / 3 submitted = 66.7%
    let reject_text = definition_text(&oct_report, "First-Pass Rejection Ratio");
    assert!(
        reject_text.starts_with("66.7% (2 of 3 claims submitted"),
        "unexpected First-Pass Rejection Ratio: {reject_text}"
    );
    assert!(
        reject_text.contains("1 rejected, 1 denied"),
        "missing breakdown: {reject_text}"
    );

    // Empty window gives "Not available"
    let empty_window = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-01-01")),
            to: Some(date("2026-01-31")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(
        definition_text(&empty_window, "Clean Claim Rate").starts_with("Not available:"),
        "expected Not available"
    );
    assert!(
        definition_text(&empty_window, "First-Pass Rejection Ratio").starts_with("Not available:"),
        "expected Not available"
    );
}

#[test]
fn scopes_by_held_offices_office_filter_permission_and_refuses_invalid_tokens() {
    let mut books = setup_books();
    insert_prakari_chicago_office(&books.db);

    let (_pn, cn, covn) = insured_patient(&books, "n1", "Nora", "North", NORTH, DELTA_PLAN);
    let (cl_north, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "north",
            chart_id: &cn,
            coverage_id: &covn,
            office_id: NORTH,
            day: (2026, 11, 1),
            fee_cents: 10_000,
            allowed_schedule_id: DELTA_SCHEDULE,
            allowed_cents: 10_000,
        },
    );

    let (_ps, cs, covs) = insured_patient(&books, "s1", "Sam", "South", SOUTH, AETNA_PLAN);
    let (cl_south, _) = create_and_submit_claim(
        &mut books,
        &ClaimFixture {
            key: "south",
            chart_id: &cs,
            coverage_id: &covs,
            office_id: SOUTH,
            day: (2026, 11, 1),
            fee_cents: 20_000,
            allowed_schedule_id: AETNA_SCHEDULE,
            allowed_cents: 20_000,
        },
    );

    set_day(&mut books, 2026, 11, 15);

    // Full reader sees both
    let all = run(&books, &READER, &ReportRequest::default()).unwrap();
    assert_eq!(all.totals.as_ref().unwrap()[1], Cell::Number(2));
    assert_eq!(all.totals.as_ref().unwrap()[3], Cell::Number(30_000));
    assert!(
        definition_text(&all, "Clean Claim Rate").starts_with("0.0% (0 of 2 claims submitted"),
        "expected both offices in full rate denominator"
    );

    // Office filter to SOUTH sees only Chicago claim
    let south_only = run(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(south_only.rows.len(), 1);
    assert_eq!(south_only.rows[0].key, cl_south);
    assert!(
        definition_text(&south_only, "Clean Claim Rate")
            .starts_with("0.0% (0 of 1 claims submitted"),
        "expected office filter to scope rate denominator"
    );

    // NORTH_ONLY reader with ReportFinancial only sees NORTH claim
    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let held = run(
        &books,
        &north_reader,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(held.rows.len(), 1);
    assert_eq!(held.rows[0].key, cl_north);
    assert!(
        definition_text(&held, "Clean Claim Rate").starts_with("0.0% (0 of 1 claims submitted"),
        "expected held offices to scope rate denominator"
    );

    // Reader with only ReportProduction is denied (NotFound)
    limited_reader(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);
    assert!(matches!(
        run(
            &books,
            &Reader {
                user_id: PRODUCTION_ONLY
            },
            &ReportRequest::default(),
        ),
        Err(ReportError::NotFound)
    ));

    // Invalid group_by and invalid drill tokens refused cleanly
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("bogus".to_string()),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::Invalid("group_by"))
    ));
    for bad_drill in ["", "bogus", "bucket:10-20", "carrier:", "0-30"] {
        assert!(
            matches!(
                run(
                    &books,
                    &READER,
                    &ReportRequest {
                        drill: Some(bad_drill.to_string()),
                        ..ReportRequest::default()
                    }
                ),
                Err(ReportError::Invalid("drill"))
            ),
            "expected Invalid(drill) for {bad_drill:?}"
        );
    }
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("worklist".to_string()),
                drill: Some("all".to_string()),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::Invalid("drill"))
    ));
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                drill: Some("all".to_string()),
                ..ReportRequest::default()
            }
        ),
        Ok(report) if report.columns[0].kind == ColumnKind::Text && report.columns[0].phi
    ));
}
