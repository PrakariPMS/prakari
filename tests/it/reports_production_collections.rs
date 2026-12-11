use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::adjustments::{self, NewPatientAdjustment};
use prakari::charges;
use prakari::claims::{
    self, ClaimAllocation, EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob,
    NewInsuranceReceipt, NewRecoupment,
};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewReceipt, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const DR_GRACE: &str = PRAKARI_PROVIDER;
const DR_RAO: &str = "01JA0000000000000000000402";
const DELTA: &str = "01JA0000000000000000000410";
const DELTA_PLAN: &str = "01JA0000000000000000000411";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000412";
const AETNA: &str = "01JA0000000000000000000413";
const AETNA_PLAN: &str = "01JA0000000000000000000414";
const AETNA_SCHEDULE: &str = "01JA0000000000000000000415";
const NORTH_ONLY: &str = "01JA0000000000000000000491";
const PROD_ONLY: &str = "01JA0000000000000000000492";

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

fn pc_books() -> Books {
    let mut books = books();
    set_day(&mut books, 2026, 11, 15);
    file_billing_identifiers(&books.db);
    execute(
        &books.db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000PC01', ?1, 'bank', 'Operating Bank')",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000PC03', ?1, 'unapplied_payer_funds', 'Unapplied Payer Funds')",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-pc-extra', 'Extra Money', 1)",
        [],
    );
    for perm in ["money.adjust", "money.refund"] {
        execute(
            &books.db,
            "INSERT INTO role_permission (role_id, permission) VALUES ('role-pc-extra', ?1)",
            [perm],
        );
    }
    execute(
        &books.db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA000000000000000000PC02', ?1, 'role-pc-extra', NULL, '2020-01-01')",
        [PRAKARI_ACTOR],
    );
    books
}

fn add_provider(books: &Books, id: &str, name: &str) {
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role, npi) \
         VALUES (?1, ?2, ?3, 'dentist', '1234567893')",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn add_carrier_and_plan(
    books: &Books,
    carrier_id: &str,
    carrier_name: &str,
    plan_id: &str,
    plan_name: &str,
    schedule_id: &str,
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
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        [
            plan_id,
            PRAKARI_PRACTICE,
            carrier_id,
            plan_name,
            schedule_id,
        ],
    );
}

fn add_coverage(books: &Books, coverage_id: &str, chart_id: &str, plan_id: &str, person_id: &str) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-1001', 'primary', '2020-01-01')",
        [coverage_id, chart_id, plan_id, person_id],
    );
}

fn add_patient(books: &Books, key: &str, first: &str, last: &str) -> (String, String, String) {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, person_id, chart_id)
}

fn add_code(books: &Books, code_id: &str, code: &str, fee_cents: i64) {
    insert_code(&books.db, code_id, code);
    insert_fee(&books.db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
}

fn charge_proc(
    books: &Books,
    key: &str,
    chart_id: &str,
    code_id: &str,
    office_id: &str,
    provider_id: &str,
    service_on: &str,
) -> (String, String) {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: date(service_on),
            provider_id,
            office_id,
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
    let entry_id = charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    (procedure_id, entry_id)
}

fn submit_claim(
    books: &Books,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedure_id: &str,
) -> String {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-create"), "hash"),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    claim_id
}

fn run_pc(books: &Books, req: &ReportRequest) -> Report {
    catalog::run_report(&books.db, &READER, "production_collections", req).unwrap()
}

fn num(cell: &Cell) -> i64 {
    match cell {
        Cell::Number(v) => *v,
        other => panic!("expected Cell::Number, got {other:?}"),
    }
}

fn metric_slice(cells: &[Cell], start: usize) -> ([i64; 9], &Cell) {
    (
        [
            num(&cells[start]),
            num(&cells[start + 1]),
            num(&cells[start + 2]),
            num(&cells[start + 3]),
            num(&cells[start + 4]),
            num(&cells[start + 5]),
            num(&cells[start + 6]),
            num(&cells[start + 7]),
            num(&cells[start + 8]),
        ],
        &cells[start + 9],
    )
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    let role_id = format!("role-{user_id}");
    insert_user(&books.db, user_id, "Limited reader");
    create_role(&books.db, &role_id, &role_id, &[permission]);
    assign_role(&books.db, user_id, &role_id, office);
}

fn audited_patients(books: &Books, action: &str) -> Vec<String> {
    let mut stmt = books
        .db
        .conn()
        .prepare(
            "SELECT DISTINCT patient_id FROM audit_event \
             WHERE action = ?1 AND patient_id IS NOT NULL ORDER BY patient_id",
        )
        .unwrap();
    stmt.query_map([action], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn reconciles_to_the_exact_cent_with_production_and_provider_collections_across_groupings() {
    let mut books = pc_books();
    insert_prakari_chicago_office(&books.db);
    add_provider(&books, DR_RAO, "Dr. Rao");
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );

    let crown_code = "01JA0000000000000000000421";
    let fill_code = "01JA0000000000000000000422";
    add_code(&books, crown_code, "D2740", 120_000);
    insert_fee(&books.db, DELTA_SCHEDULE, crown_code, Some(100_000));
    add_code(&books, fill_code, "D2391", 40_000);

    let (_, insured_person, insured_chart) = add_patient(&books, "pc-ins", "Nora", "Vance");
    add_coverage(
        &books,
        "01JA0000000000000000000425",
        &insured_chart,
        DELTA_PLAN,
        &insured_person,
    );

    // Insured crown at North by Dr. Grace: $1,200 gross, $200 write-off, $600 ins, $300 pat,
    // plus $50 carrier recoupment.
    set_day(&mut books, 2026, 11, 2);
    let (crown_proc, _) = charge_proc(
        &books,
        "crown",
        &insured_chart,
        crown_code,
        NORTH,
        DR_GRACE,
        "2026-11-02",
    );
    let claim_id = submit_claim(
        &books,
        "crown-claim",
        &insured_chart,
        "01JA0000000000000000000425",
        &crown_proc,
    );
    set_day(&mut books, 2026, 11, 6);
    claims::post_eob(
        &books.db,
        &request("crown-eob", "hash"),
        &NewEob {
            claim_id: &claim_id,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &crown_proc,
                allowed_cents: 100_000,
                write_off_cents: 20_000,
                insurer_cents: 60_000,
                patient_cents: 40_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    set_day(&mut books, 2026, 11, 8);
    receipts::post_receipt(
        &books.db,
        &request("pat-pay-north", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &insured_person,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 30_000,
            allocations: &[NewAllocation {
                procedure_id: &crown_proc,
                amount_cents: 30_000,
            }],
        },
    )
    .unwrap();
    set_day(&mut books, 2026, 11, 9);
    claims::post_recoupment(
        &books.db,
        &request("crown-recoup", "hash"),
        &NewRecoupment {
            claim_id: &claim_id,
            procedure_id: &crown_proc,
            method: InsurerPaymentMethod::Check,
            amount_cents: 5_000,
            reason_code: Some("CO-45"),
            reason: "Payer audit adjustment",
        },
    )
    .unwrap();

    // Self-pay filling at South by Dr. Rao ($400) + North by Dr. Grace ($400) paid together
    // on one $900 receipt ($400 + $400 allocated + $100 overpayment refunded pro-rata $50/$50),
    // plus a $100 unapplied prepayment on another receipt so Cash receipts != allocated receipts.
    set_day(&mut books, 2026, 11, 10);
    let (fill_north, _) = charge_proc(
        &books,
        "fill-n",
        &books.chart_id,
        fill_code,
        NORTH,
        DR_GRACE,
        "2026-11-10",
    );
    let (fill_south, _) = charge_proc(
        &books,
        "fill-s",
        &books.chart_id,
        fill_code,
        SOUTH,
        DR_RAO,
        "2026-11-10",
    );
    let combined_rcpt = receipts::post_receipt(
        &books.db,
        &request("combined-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 90_000,
            allocations: &[
                NewAllocation {
                    procedure_id: &fill_north,
                    amount_cents: 40_000,
                },
                NewAllocation {
                    procedure_id: &fill_south,
                    amount_cents: 40_000,
                },
            ],
        },
    )
    .unwrap();
    set_day(&mut books, 2026, 11, 11);
    receipts::refund_receipt(
        &books.db,
        &request("combined-refund", "hash"),
        &combined_rcpt,
        10_000,
        Tender::Check,
        "Overpayment return",
    )
    .unwrap();
    // Unapplied patient prepayment ($150) adds to Cash receipts (in period) but NOT Patient receipts.
    receipts::post_receipt(
        &books.db,
        &request("prepay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 15_000,
            allocations: &[],
        },
    )
    .unwrap();
    // Patient adjustment (discount) at South: $50.
    adjustments::post_patient_adjustment(
        &books.db,
        &request("south-adj", "hash"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: SOUTH,
            amount_cents: 5_000,
            reason: "Courtesy discount",
        },
    )
    .unwrap();

    let period_req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        ..ReportRequest::default()
    };

    let pc_month = run_pc(&books, &period_req);
    assert_eq!(pc_month.name, "production_collections");
    assert_eq!(pc_month.rows.len(), 1);
    assert_eq!(pc_month.rows[0].key, "2026-11");
    assert_eq!(pc_month.totals_drill, Some("all".to_string()));
    assert!(!pc_month.drilled);

    let (m_vals, m_rate) = metric_slice(&pc_month.rows[0].cells, 1);
    // Gross = 120k + 40k + 40k = 200k; WO = 20k; Disc = 5k; Net Prod = 175k
    // Pat Rec = 30k + 40k + 40k = 110k; Ins Rec = 60k; Refunds+Recoup = 10k + 5k = 15k
    // Net Coll = 110k + 60k - 15k = 155k
    // Cash Rec = 60k (EOB check) + 30k + 90k + 15k = 195k
    // Rate = round(155_000 * 10_000 / 175_000) = round(8857.142...) = 8857
    assert_eq!(
        m_vals,
        [
            200_000, 20_000, 5_000, 175_000, 110_000, 60_000, 15_000, 155_000, 195_000
        ]
    );
    assert_eq!(*m_rate, Cell::Number(8_857));
    assert_eq!(
        metric_slice(pc_month.totals.as_ref().unwrap(), 1),
        (m_vals, m_rate)
    );

    // Exact cent tie to `production` report totals & per-office rows.
    let prod_office = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            group_by: Some("office".to_string()),
            ..period_req.clone()
        },
    )
    .unwrap();
    let pc_office = run_pc(
        &books,
        &ReportRequest {
            group_by: Some("office".to_string()),
            ..period_req.clone()
        },
    );
    let prod_totals = prod_office.totals.as_ref().unwrap();
    let (pc_tot, _) = metric_slice(pc_office.totals.as_ref().unwrap(), 1);
    assert_eq!(pc_tot[0], num(&prod_totals[1]));
    assert_eq!(pc_tot[1] + pc_tot[2], num(&prod_totals[2]));
    assert_eq!(pc_tot[3], num(&prod_totals[3]));
    for office_id in [NORTH, SOUTH] {
        let prow = prod_office
            .rows
            .iter()
            .find(|r| r.key == office_id)
            .unwrap();
        let crow = pc_office.rows.iter().find(|r| r.key == office_id).unwrap();
        let (cv, _) = metric_slice(&crow.cells, 1);
        assert_eq!(cv[0], num(&prow.cells[1]));
        assert_eq!(cv[1] + cv[2], num(&prow.cells[2]));
        assert_eq!(cv[3], num(&prow.cells[3]));
    }

    // Exact cent tie to `provider_collections` report on collections & refunds (including pro-rata!).
    let prov_coll = catalog::run_report(
        &books.db,
        &READER,
        "provider_collections",
        &ReportRequest {
            group_by: Some("office_provider".to_string()),
            ..period_req.clone()
        },
    )
    .unwrap();
    let pc_op = run_pc(
        &books,
        &ReportRequest {
            group_by: Some("office_provider".to_string()),
            ..period_req.clone()
        },
    );
    let pcoll_tot = prov_coll.totals.as_ref().unwrap();
    let (pc_op_tot, _) = metric_slice(pc_op.totals.as_ref().unwrap(), 2);
    assert_eq!(pc_op_tot[4] + pc_op_tot[5], num(&pcoll_tot[2]));
    assert_eq!(pc_op_tot[1] + pc_op_tot[2], num(&pcoll_tot[3]));
    assert_eq!(pc_op_tot[6], num(&pcoll_tot[4]));

    // Each provider row ties on collections and pro-rata refunds ($50 North/Grace + $50 recoup = $100, $50 South/Rao).
    for (office, provider) in [(NORTH, DR_GRACE), (SOUTH, DR_RAO)] {
        let key = format!("{office}:{provider}");
        let p_row = prov_coll.rows.iter().find(|r| r.key == key).unwrap();
        let c_row = pc_op.rows.iter().find(|r| r.key == key).unwrap();
        let (cv, _) = metric_slice(&c_row.cells, 2);
        assert_eq!(cv[4] + cv[5], num(&p_row.cells[2]));
        assert_eq!(cv[6], num(&p_row.cells[4]));
    }

    // Payer grouping separates Delta vs Self-pay cleanly and sums to totals.
    let pc_payer = run_pc(
        &books,
        &ReportRequest {
            group_by: Some("payer".to_string()),
            ..period_req
        },
    );
    let delta_row = pc_payer.rows.iter().find(|r| r.key == DELTA).unwrap();
    let self_row = pc_payer.rows.iter().find(|r| r.key == "self_pay").unwrap();
    let (dv, dr) = metric_slice(&delta_row.cells, 1);
    let (sv, sr) = metric_slice(&self_row.cells, 1);
    // Delta: Gross 120k, WO 20k, Disc 0, Net Prod 100k, Pat 30k, Ins 60k, Recoup 5k, Net Coll 85k, Cash 90k, Rate 8500
    assert_eq!(
        dv,
        [
            120_000, 20_000, 0, 100_000, 30_000, 60_000, 5_000, 85_000, 90_000
        ]
    );
    assert_eq!(*dr, Cell::Number(8_500));
    // Self-pay: Gross 80k, WO 0, Disc 5k, Net Prod 75k, Pat 80k, Ins 0, Refund 10k, Net Coll 70k, Cash 105k, Rate 9333
    assert_eq!(
        sv,
        [80_000, 0, 5_000, 75_000, 80_000, 0, 10_000, 70_000, 105_000]
    );
    assert_eq!(*sr, Cell::Number(9_333));
}

#[test]
fn non_divisible_collection_rate_rounds_half_up_and_handles_zero_denominator() {
    let mut books = pc_books();
    add_provider(&books, DR_RAO, "Dr. Rao");
    let code_a = "01JA0000000000000000000431";
    let code_b = "01JA0000000000000000000432";
    let code_c = "01JA0000000000000000000433";
    add_code(&books, code_a, "D1110", 30_000);
    add_code(&books, code_b, "D1120", 30_000);
    add_code(&books, code_c, "D1130", 20_000);

    set_day(&mut books, 2026, 9, 10);
    let (p1, _) = charge_proc(
        &books,
        "r-one-third",
        &books.chart_id,
        code_a,
        NORTH,
        DR_GRACE,
        "2026-09-10",
    );
    receipts::post_receipt(
        &books.db,
        &request("pay-one-third", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 10_000,
            allocations: &[NewAllocation {
                procedure_id: &p1,
                amount_cents: 10_000,
            }],
        },
    )
    .unwrap();

    // Exact 2/3 -> 6666.666... -> rounds half-up to 6667 bp.
    set_day(&mut books, 2026, 10, 10);
    let (p2, _) = charge_proc(
        &books,
        "r-two-thirds",
        &books.chart_id,
        code_b,
        NORTH,
        DR_RAO,
        "2026-10-10",
    );
    receipts::post_receipt(
        &books.db,
        &request("pay-two-thirds", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 20_000,
            allocations: &[NewAllocation {
                procedure_id: &p2,
                amount_cents: 20_000,
            }],
        },
    )
    .unwrap();

    // Exact halfway 1 / 20_000 = 0.5 bp -> rounds half-up to 1 bp.
    set_day(&mut books, 2026, 11, 10);
    let (p3, _) = charge_proc(
        &books,
        "r-half-bp",
        &books.chart_id,
        code_c,
        NORTH,
        DR_GRACE,
        "2026-11-10",
    );
    receipts::post_receipt(
        &books.db,
        &request("pay-half-bp", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 1,
            allocations: &[NewAllocation {
                procedure_id: &p3,
                amount_cents: 1,
            }],
        },
    )
    .unwrap();

    // December has only a receipt (no production) -> rate must be Empty.
    set_day(&mut books, 2026, 12, 5);
    receipts::post_receipt(
        &books.db,
        &request("dec-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 5_000,
            allocations: &[NewAllocation {
                procedure_id: &p3,
                amount_cents: 5_000,
            }],
        },
    )
    .unwrap();

    let report = run_pc(
        &books,
        &ReportRequest {
            from: Some(date("2026-09-01")),
            to: Some(date("2026-12-31")),
            ..ReportRequest::default()
        },
    );
    let rate_for =
        |month: &str| report.rows.iter().find(|r| r.key == month).unwrap().cells[10].clone();
    assert_eq!(rate_for("2026-09"), Cell::Number(3_333));
    assert_eq!(rate_for("2026-10"), Cell::Number(6_667));
    assert_eq!(rate_for("2026-11"), Cell::Number(1));
    assert_eq!(rate_for("2026-12"), Cell::Empty);
}

#[test]
fn over_100_percent_monthly_collection_rate_is_explained_by_cohort_mode() {
    let mut books = pc_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let crown_code = "01JA0000000000000000000441";
    let fill_code = "01JA0000000000000000000442";
    add_code(&books, crown_code, "D2740", 100_000);
    insert_fee(&books.db, DELTA_SCHEDULE, crown_code, Some(95_000));
    add_code(&books, fill_code, "D2391", 50_000);

    let (_, ins_person, ins_chart) = add_patient(&books, "cohort-ins", "Elena", "Reyes");
    add_coverage(
        &books,
        "01JA0000000000000000000445",
        &ins_chart,
        DELTA_PLAN,
        &ins_person,
    );

    // October: $1,000 crown serviced & charged; $200 patient paid in Oct; claim submitted.
    set_day(&mut books, 2026, 10, 5);
    let (oct_crown, _) = charge_proc(
        &books,
        "oct-crown",
        &ins_chart,
        crown_code,
        NORTH,
        DR_GRACE,
        "2026-10-05",
    );
    let oct_claim = submit_claim(
        &books,
        "oct-claim",
        &ins_chart,
        "01JA0000000000000000000445",
        &oct_crown,
    );
    receipts::post_receipt(
        &books.db,
        &request("oct-pat-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &ins_person,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 20_000,
            allocations: &[NewAllocation {
                procedure_id: &oct_crown,
                amount_cents: 20_000,
            }],
        },
    )
    .unwrap();

    // November: $500 filling serviced & charged with $450 collected ($50 true leakage),
    // AND Delta pays $750 + $50 write-off on the October crown!
    set_day(&mut books, 2026, 11, 10);
    let (nov_fill, _) = charge_proc(
        &books,
        "nov-fill",
        &books.chart_id,
        fill_code,
        NORTH,
        DR_GRACE,
        "2026-11-10",
    );
    receipts::post_receipt(
        &books.db,
        &request("nov-pat-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 45_000,
            allocations: &[NewAllocation {
                procedure_id: &nov_fill,
                amount_cents: 45_000,
            }],
        },
    )
    .unwrap();
    claims::post_eob(
        &books.db,
        &request("nov-eob-for-oct", "hash"),
        &NewEob {
            claim_id: &oct_claim,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Eft),
            lines: &[EobLine {
                procedure_id: &oct_crown,
                allowed_cents: 95_000,
                write_off_cents: 5_000,
                insurer_cents: 75_000,
                patient_cents: 20_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    let oct_nov = ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-11-30")),
        ..ReportRequest::default()
    };

    // Monthly mode: Nov looks like 266.7% collection rate due to prior-AR recovery!
    let monthly = run_pc(&books, &oct_nov);
    let oct_m = monthly.rows.iter().find(|r| r.key == "2026-10").unwrap();
    let nov_m = monthly.rows.iter().find(|r| r.key == "2026-11").unwrap();
    let (oct_mv, oct_mr) = metric_slice(&oct_m.cells, 1);
    let (nov_mv, nov_mr) = metric_slice(&nov_m.cells, 1);
    assert_eq!(oct_mv[3], 100_000);
    assert_eq!(oct_mv[7], 20_000);
    assert_eq!(*oct_mr, Cell::Number(2_000));
    assert_eq!(nov_mv[3], 45_000); // 50k - 5k write-off posted in Nov
    assert_eq!(nov_mv[7], 120_000); // 45k + 75k
    assert_eq!(*nov_mr, Cell::Number(26_667)); // 266.7% > 100%!

    // Cohort mode: cleanly reveals 100.0% recovery on Oct work and 90.0% ($50 open) on Nov work!
    let cohort = run_pc(
        &books,
        &ReportRequest {
            group_by: Some("cohort".to_string()),
            ..oct_nov
        },
    );
    let oct_c = cohort.rows.iter().find(|r| r.key == "2026-10").unwrap();
    let nov_c = cohort.rows.iter().find(|r| r.key == "2026-11").unwrap();
    let (oct_cv, oct_cr) = metric_slice(&oct_c.cells, 1);
    let (nov_cv, nov_cr) = metric_slice(&nov_c.cells, 1);
    assert_eq!(
        oct_cv,
        [100_000, 5_000, 0, 95_000, 20_000, 75_000, 0, 95_000, 95_000]
    );
    assert_eq!(*oct_cr, Cell::Number(10_000));
    assert_eq!(nov_cv, [50_000, 0, 0, 50_000, 45_000, 0, 0, 45_000, 45_000]);
    assert_eq!(*nov_cr, Cell::Number(9_000));

    // Running cohort for October ONLY still sums November's standing recovery on October's work,
    // while Cash receipts (in period) reflects only the $200 received inside October!
    let oct_only_cohort = run_pc(
        &books,
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            group_by: Some("cohort".to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(oct_only_cohort.rows.len(), 1);
    let (ocv, ocr) = metric_slice(&oct_only_cohort.rows[0].cells, 1);
    assert_eq!(
        ocv,
        [100_000, 5_000, 0, 95_000, 20_000, 75_000, 0, 95_000, 20_000]
    );
    assert_eq!(*ocr, Cell::Number(10_000));
}

#[test]
fn multi_office_scoping_and_permission_enforcement_with_procedure_first_attribution() {
    let mut books = pc_books();
    insert_prakari_chicago_office(&books.db);
    add_provider(&books, DR_RAO, "Dr. Rao");
    let code = "01JA0000000000000000000451";
    add_code(&books, code, "D2740", 100_000);

    set_day(&mut books, 2026, 11, 5);
    let (north_proc, _) = charge_proc(
        &books,
        "north-p",
        &books.chart_id,
        code,
        NORTH,
        DR_GRACE,
        "2026-11-05",
    );
    let (south_proc, _) = charge_proc(
        &books,
        "south-p",
        &books.chart_id,
        code,
        SOUTH,
        DR_RAO,
        "2026-11-05",
    );
    // Simulate a cross-office discount line tagged with SOUTH on NORTH's procedure:
    // procedure-first attribution MUST attribute it to NORTH / DR_GRACE.
    let cmd_id = "01JA000000000000000000PC99";
    execute(
        &books.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_patient_adjustment', ?1, 'hash', '', '2026-11-06T12:00:00.000Z')",
        [cmd_id, PRAKARI_ACTOR],
    );
    let disc_acct: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = 'discount'",
            [PRAKARI_PRACTICE],
            |r| r.get(0),
        )
        .unwrap();
    let ar_acct: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = 'accounts_receivable'",
            [PRAKARI_PRACTICE],
            |r| r.get(0),
        )
        .unwrap();
    let mut d_line = NewLine::debit(&disc_acct, SOUTH, 10_000);
    d_line.procedure_id = Some(&north_proc);
    d_line.provider_id = Some(DR_RAO);
    d_line.chart_id = Some(&books.chart_id);
    let mut a_line = NewLine::credit(&ar_acct, SOUTH, 10_000);
    a_line.procedure_id = Some(&north_proc);
    a_line.provider_id = Some(DR_RAO);
    a_line.chart_id = Some(&books.chart_id);
    a_line.responsible_person_id = Some(&books.person_id);
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-11-06"),
            command_id: cmd_id,
            lines: &[d_line, a_line],
        },
    )
    .unwrap();

    receipts::post_receipt(
        &books.db,
        &request("pay-south", "hash"),
        &NewReceipt {
            office_id: SOUTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 80_000,
            allocations: &[NewAllocation {
                procedure_id: &south_proc,
                amount_cents: 80_000,
            }],
        },
    )
    .unwrap();

    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        group_by: Some("office".to_string()),
        ..ReportRequest::default()
    };

    let north_view =
        catalog::run_report(&books.db, &north_reader, "production_collections", &req).unwrap();
    assert_eq!(north_view.rows.len(), 1);
    assert_eq!(north_view.rows[0].key, NORTH);
    let (nv, _) = metric_slice(&north_view.rows[0].cells, 1);
    assert_eq!(nv[0], 100_000);
    assert_eq!(nv[2], 10_000); // cross-office line followed procedure to NORTH
    assert_eq!(nv[3], 90_000);
    assert_eq!(nv[4], 0); // SOUTH receipt hidden from NORTH-only reader

    // Filtering to unheld SOUTH office returns empty rows.
    let unheld = catalog::run_report(
        &books.db,
        &north_reader,
        "production_collections",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..req.clone()
        },
    )
    .unwrap();
    assert!(unheld.rows.is_empty());

    // Cohort mode also respects held office scope.
    let north_cohort = catalog::run_report(
        &books.db,
        &north_reader,
        "production_collections",
        &ReportRequest {
            group_by: Some("cohort".to_string()),
            ..req
        },
    )
    .unwrap();
    assert_eq!(north_cohort.rows.len(), 1);
    assert_eq!(num(&north_cohort.rows[0].cells[1]), 100_000);

    // Without ReportFinancial, report is hidden from index and denied with audit row.
    limited_reader(&books, PROD_ONLY, Permission::ReportProduction, None);
    let prod_reader = Reader { user_id: PROD_ONLY };
    let index = catalog::index(&books.db, &prod_reader).unwrap();
    assert!(index.iter().all(|d| d.name != "production_collections"));
    let denied = catalog::run_report(
        &books.db,
        &prod_reader,
        "production_collections",
        &ReportRequest::default(),
    );
    assert!(matches!(denied, Err(ReportError::NotFound)));
    let last: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        last,
        (
            "production_collections".to_string(),
            "denied".to_string(),
            Some("report.financial".to_string()),
        )
    );
}

#[test]
fn drills_tie_to_parent_rows_audit_shown_patients_and_reject_invalid_tokens() {
    let mut books = pc_books();
    insert_prakari_chicago_office(&books.db);
    add_provider(&books, DR_RAO, "Dr. Rao");
    add_carrier_and_plan(
        &books,
        AETNA,
        "Aetna",
        AETNA_PLAN,
        "Aetna PPO",
        AETNA_SCHEDULE,
    );
    let code = "01JA0000000000000000000461";
    add_code(&books, code, "D2740", 90_000);
    insert_fee(&books.db, AETNA_SCHEDULE, code, Some(80_000));

    let (p2_id, p2_person, p2_chart) = add_patient(&books, "drill-p2", "Marcus", "Lin");
    add_coverage(
        &books,
        "01JA0000000000000000000465",
        &p2_chart,
        AETNA_PLAN,
        &p2_person,
    );

    set_day(&mut books, 2026, 10, 12);
    let (proc1, _) = charge_proc(
        &books,
        "d-proc1",
        &books.chart_id,
        code,
        NORTH,
        DR_GRACE,
        "2026-10-12",
    );
    receipts::post_receipt(
        &books.db,
        &request("d-pay1", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 60_000,
            allocations: &[NewAllocation {
                procedure_id: &proc1,
                amount_cents: 60_000,
            }],
        },
    )
    .unwrap();

    set_day(&mut books, 2026, 11, 8);
    let (proc2, _) = charge_proc(
        &books,
        "d-proc2",
        &p2_chart,
        code,
        SOUTH,
        DR_RAO,
        "2026-11-08",
    );
    let claim2 = submit_claim(
        &books,
        "d-claim2",
        &p2_chart,
        "01JA0000000000000000000465",
        &proc2,
    );
    claims::post_eob(
        &books.db,
        &request("d-eob2", "hash"),
        &NewEob {
            claim_id: &claim2,
            office_id: SOUTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &proc2,
                allowed_cents: 80_000,
                write_off_cents: 10_000,
                insurer_cents: 50_000,
                patient_cents: 30_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    // Add an unapplied held carrier payment so Cash receipts has a non-patient row too.
    claims::post_insurance_receipt(
        &books.db,
        &request("d-held-ins", "hash"),
        &NewInsuranceReceipt {
            office_id: SOUTH,
            carrier_id: AETNA,
            method: InsurerPaymentMethod::Eft,
            amount_cents: 12_000,
            allocations: &[] as &[ClaimAllocation],
        },
    )
    .unwrap();

    let base_req = ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-11-30")),
        ..ReportRequest::default()
    };

    // Summary runs produce ZERO patient read-audit rows.
    for group in [
        "month",
        "provider",
        "office",
        "office_provider",
        "payer",
        "cohort",
    ] {
        let summary = run_pc(
            &books,
            &ReportRequest {
                group_by: Some(group.to_string()),
                ..base_req.clone()
            },
        );
        assert_eq!(summary.totals_drill, Some("all".to_string()));
        assert!(!summary.drilled);
    }
    assert_eq!(
        audited_patients(&books, "production_collections"),
        Vec::<String>::new()
    );

    // Drill every row and "all" across every grouping and verify exact tie-out!
    for (group, leading) in [
        ("month", 1usize),
        ("provider", 1),
        ("office", 1),
        ("office_provider", 2),
        ("payer", 1),
        ("cohort", 1),
    ] {
        let summary = run_pc(
            &books,
            &ReportRequest {
                group_by: Some(group.to_string()),
                ..base_req.clone()
            },
        );
        for row in &summary.rows {
            let token = row.drill.clone().unwrap();
            let drill = run_pc(
                &books,
                &ReportRequest {
                    group_by: Some(group.to_string()),
                    drill: Some(token),
                    ..base_req.clone()
                },
            );
            assert!(drill.drilled);
            assert_eq!(drill.totals_drill, None);
            assert!(drill.columns[1].phi);
            assert_eq!(drill.columns[1].key, "patient");
            let drill_tot = drill.totals.as_ref().unwrap();
            assert_eq!(&drill_tot[6..], &row.cells[leading..]);
        }
        let all_drill = run_pc(
            &books,
            &ReportRequest {
                group_by: Some(group.to_string()),
                drill: Some("all".to_string()),
                ..base_req.clone()
            },
        );
        assert!(all_drill.drilled);
        assert_eq!(
            &all_drill.totals.as_ref().unwrap()[6..],
            &summary.totals.as_ref().unwrap()[leading..]
        );
    }

    // Both shown patients were audited on drill.
    let mut expected_patients = vec![books.patient_id.clone(), p2_id];
    expected_patients.sort();
    assert_eq!(
        audited_patients(&books, "production_collections"),
        expected_patients
    );

    // Invalid group_by and drill tokens are rejected with ReportError::Invalid.
    for bad_group in ["", "bad", "day", "consolidated"] {
        assert!(matches!(
            catalog::run_report(
                &books.db,
                &READER,
                "production_collections",
                &ReportRequest {
                    group_by: Some(bad_group.to_string()),
                    ..base_req.clone()
                },
            ),
            Err(ReportError::Invalid("group_by"))
        ));
    }
    for bad_drill in [
        "",
        "bad",
        "month:2026-13",
        "month:not-a-month",
        "cohort:2026-00",
        "provider:",
        "office:",
        "office_provider:only_one",
        "office_provider:a:",
        "office_provider::b",
        "payer:",
        "payer:a:b",
    ] {
        assert!(matches!(
            catalog::run_report(
                &books.db,
                &READER,
                "production_collections",
                &ReportRequest {
                    drill: Some(bad_drill.to_string()),
                    ..base_req.clone()
                },
            ),
            Err(ReportError::Invalid("drill"))
        ));
    }
}

#[test]
fn reversing_a_receipt_after_unapplying_an_allocation_keeps_production_collections_exact() {
    let books = pc_books();
    insert_prakari_chicago_office(&books.db);
    add_provider(&books, DR_RAO, "Dr. Rao");
    add_code(&books, "01JA0000000000000000000R01", "D2740", 33_333);
    add_code(&books, "01JA0000000000000000000R02", "D2750", 44_445);

    let (proc_north, _) = charge_proc(
        &books,
        "unapply-rev-north",
        &books.chart_id,
        "01JA0000000000000000000R01",
        NORTH,
        DR_GRACE,
        "2026-11-15",
    );
    let (proc_south, _) = charge_proc(
        &books,
        "unapply-rev-south",
        &books.chart_id,
        "01JA0000000000000000000R02",
        SOUTH,
        DR_RAO,
        "2026-11-15",
    );

    // 1. Receipt with unevenly dividing allocations across both offices/providers,
    //    one receipt-time allocation unapplied, then the whole receipt reversed.
    //    journal::reverse_entry_today reverses both the post_receipt entry and the
    //    paired unapply_allocation entry; net collections impact must be exactly $0.00.
    let rcpt_voided = receipts::post_receipt(
        &books.db,
        &request("pc-unapply-rev-rcpt", "pc-unapply-rev-rcpt"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            amount_cents: 31_111,
            method: "card",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &proc_north,
                    amount_cents: 11_111,
                },
                NewAllocation {
                    procedure_id: &proc_south,
                    amount_cents: 19_999,
                },
            ],
        },
    )
    .unwrap();
    let alloc_north: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM allocation WHERE receipt_id = ?1 AND procedure_id = ?2",
            [&rcpt_voided, &proc_north],
            |row| row.get(0),
        )
        .unwrap();
    receipts::unapply_allocation(
        &books.db,
        &request("pc-unapply-rev-unapply", "pc-unapply-rev-unapply"),
        &alloc_north,
        "Unapply before reversing receipt",
    )
    .unwrap();
    let rcpt_voided_entry: String = books
        .db
        .conn()
        .query_row(
            "SELECT je.id FROM journal_entry je \
             JOIN receipt r ON r.command_id = je.command_id \
             WHERE r.id = ?1",
            [&rcpt_voided],
            |row| row.get(0),
        )
        .unwrap();
    journal::reverse_entry_today(
        &books.db,
        &request("pc-unapply-rev-reverse", "pc-unapply-rev-reverse"),
        &rcpt_voided_entry,
    )
    .unwrap();

    // 2. Standing payment with unevenly dividing allocations across both offices/providers.
    receipts::post_receipt(
        &books.db,
        &request("pc-unapply-rev-standing", "pc-unapply-rev-standing"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            amount_cents: 22_223,
            method: "cash",
            source: None,
            allocations: &[
                NewAllocation {
                    procedure_id: &proc_north,
                    amount_cents: 7_407,
                },
                NewAllocation {
                    procedure_id: &proc_south,
                    amount_cents: 14_816,
                },
            ],
        },
    )
    .unwrap();

    let req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        group_by: Some("office_provider".to_string()),
        ..Default::default()
    };
    let pc = run_pc(&books, &req);

    // Totals: gross=77_778, wo=0, disc=0, net_prod=77_778, pat_rec=22_223, ins=0, ref=0,
    //         net_coll=22_223, cash=22_223, rate=round(22_223*10000/77_778)=2857.
    assert_eq!(
        metric_slice(pc.totals.as_ref().unwrap(), 2),
        (
            [77_778, 0, 0, 77_778, 22_223, 0, 0, 22_223, 22_223],
            &Cell::Number(2857),
        )
    );

    // Per office_provider rows must match exact standing allocations (no -11_111 drift on NORTH).
    let north_row = pc
        .rows
        .iter()
        .find(|row| row.key == format!("{NORTH}:{DR_GRACE}"))
        .unwrap();
    // NORTH: gross=33_333, net_coll=7_407, rate=round(7_407*10000/33_333)=2222.
    assert_eq!(
        metric_slice(&north_row.cells, 2),
        (
            [33_333, 0, 0, 33_333, 7_407, 0, 0, 7_407, 7_407],
            &Cell::Number(2222),
        )
    );

    let south_row = pc
        .rows
        .iter()
        .find(|row| row.key == format!("{SOUTH}:{DR_RAO}"))
        .unwrap();
    // SOUTH: gross=44_445, net_coll=14_816, rate=round(14_816*10000/44_445)=3334.
    assert_eq!(
        metric_slice(&south_row.cells, 2),
        (
            [44_445, 0, 0, 44_445, 14_816, 0, 0, 14_816, 14_816],
            &Cell::Number(3334),
        )
    );

    // Exact penny reconciliation with provider_collections.
    let prov = catalog::run_report(&books.db, &READER, "provider_collections", &req).unwrap();
    assert_eq!(prov.totals.as_ref().unwrap()[2], Cell::Number(22_223));
    let prov_north = prov
        .rows
        .iter()
        .find(|row| row.key == format!("{NORTH}:{DR_GRACE}"))
        .unwrap();
    assert_eq!(prov_north.cells[2], Cell::Number(7_407));
    let prov_south = prov
        .rows
        .iter()
        .find(|row| row.key == format!("{SOUTH}:{DR_RAO}"))
        .unwrap();
    assert_eq!(prov_south.cells[2], Cell::Number(14_816));

    // Drill-down on NORTH:DR_GRACE must tie out to the summary row.
    let drill = run_pc(
        &books,
        &ReportRequest {
            drill: north_row.drill.clone(),
            ..req
        },
    );
    assert_eq!(&drill.totals.as_ref().unwrap()[6..], &north_row.cells[2..]);
}
