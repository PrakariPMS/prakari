use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::lists::RecallKind;
use prakari::local_time::LocalRange;
use prakari::outreach::{self, OutreachReason};
use prakari::patients::{self, RecallPlan};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{AppliedFilter, Cell, Report, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const HANA: &str = "01JA0000000000000000000511";
const OPERATORY: &str = "01JA0000000000000000000501";
const NORTH_ONLY: &str = "01JA0000000000000000000591";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000592";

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

fn setup_recall_books() -> Books {
    let mut books = books();
    set_day(&mut books, 2026, 11, 20);
    execute(
        &books.db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, 6)",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, 'Hana Hygienist', 'hygienist')",
        [HANA, PRAKARI_PRACTICE],
    );
    insert_prakari_operatory(&books.db, OPERATORY, NORTH);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2020-01-01", None);
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: None,
                operatory_id: Some(OPERATORY),
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: NORTH,
                provider_id: Some(HANA),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    books
}

fn admit_at(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    office_id: &str,
) -> (String, String) {
    let (patient_id, _) = new_patient(&books.db, key, first, last);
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
    (patient_id, chart_id)
}

fn complete_trigger(books: &Books, key: &str, chart_id: &str, office_id: &str, on: &str) {
    clinical::complete_procedure(
        &books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: date(on),
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
}

fn complete_hygiene_visit(books: &Books, key: &str, patient_id: &str, on: &str, hour: u32) {
    let starts = format!("{on}T{hour:02}:00:00");
    let ends = format!("{on}T{:02}:00:00", hour + 1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let seg = |resource_id| ResourceSegment { resource_id, range };
    let appointment_id = schedule::book_appointment(
        &books.db,
        &request(key, "hash"),
        &NewAppointment {
            patient_id,
            office_id: NORTH,
            visit: range,
            operatory: Some(seg(OPERATORY)),
            dentist: None,
            hygienist: Some(seg(HANA)),
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appointment_id],
    );
}

fn run(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, "recall_completion", request)
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

#[test]
fn splits_prophy_and_perio_cohorts_handles_grace_window_month_end_clamping_and_drills() {
    let mut books = setup_recall_books();

    // --- Prophy cohort (default 6-month interval) due in October 2026 ---
    // P1: trigger 2026-04-05 -> due 2026-10-05; completed trigger on 2026-10-12 -> Completed
    let (p1, c1) = admit_at(&books, "p1", "Ada", "ProphyDone", NORTH);
    complete_trigger(&books, "p1-t1", &c1, NORTH, "2026-04-05");
    complete_trigger(&books, "p1-t2", &c1, NORTH, "2026-10-12");

    // P2: trigger 2026-04-20 -> due 2026-10-20; completed hygiene visit on 2026-11-19 (day +30 grace!) -> Completed
    let (p2, c2) = admit_at(&books, "p2", "Ben", "GraceEdge", NORTH);
    complete_trigger(&books, "p2-t1", &c2, NORTH, "2026-04-20");
    set_day(&mut books, 2026, 11, 19);
    complete_hygiene_visit(&books, "p2-hyg", &p2, "2026-11-19", 9);

    // P3: trigger 2026-04-10 -> due 2026-10-10; completed trigger on 2026-11-10 (day +31, AFTER 30-day grace) -> Overdue
    let (p3, c3) = admit_at(&books, "p3", "Cara", "TooLate", NORTH);
    complete_trigger(&books, "p3-t1", &c3, NORTH, "2026-04-10");
    complete_trigger(&books, "p3-t2", &c3, NORTH, "2026-11-10");

    // Excluded P4: superseded early visit BEFORE October (2026-04-01 then 2026-08-01 -> due 2027-02-01, NOT due in Oct)
    let (_p4, c4) = admit_at(&books, "p4", "Dan", "EarlyReset", NORTH);
    complete_trigger(&books, "p4-t1", &c4, NORTH, "2026-04-01");
    complete_trigger(&books, "p4-t2", &c4, NORTH, "2026-08-01");

    // Excluded P5: outreach stopped (declined_recall)
    let (p5, c5) = admit_at(&books, "p5", "Eva", "Stopped", NORTH);
    complete_trigger(&books, "p5-t1", &c5, NORTH, "2026-04-15");
    set_day(&mut books, 2026, 10, 1);
    outreach::set_outreach_stop(
        &books.db,
        &request("p5-stop", "hash"),
        &p5,
        Some(OutreachReason::DeclinedRecall),
    )
    .unwrap();

    // --- Perio maintenance cohort (3-month override) due in October 2026 ---
    // M1: trigger 2026-07-31 + 3m -> due 2026-10-31; completed on 2026-10-28 (early in period) -> Completed
    let (m1, cm1) = admit_at(&books, "m1", "Fay", "PerioClamp", NORTH);
    complete_trigger(&books, "m1-t1", &cm1, NORTH, "2026-07-31");
    patients::set_recall_plan(
        &books.db,
        &request("m1-plan", "hash"),
        &RecallPlan {
            patient_id: &m1,
            interval_months: Some(3),
            kind: RecallKind::PerioMaintenance,
            restart: false,
        },
    )
    .unwrap();
    complete_trigger(&books, "m1-t2", &cm1, NORTH, "2026-10-28");

    // M2: trigger 2025-01-10, restarted recall_from = 2026-07-15 with 3m -> due 2026-10-15, no visit -> Overdue
    let (m2, cm2) = admit_at(&books, "m2", "Gus", "PerioRestart", NORTH);
    complete_trigger(&books, "m2-t1", &cm2, NORTH, "2025-01-10");
    set_day(&mut books, 2026, 7, 15);
    patients::set_recall_plan(
        &books.db,
        &request("m2-plan", "hash"),
        &RecallPlan {
            patient_id: &m2,
            interval_months: Some(3),
            kind: RecallKind::PerioMaintenance,
            restart: true,
        },
    )
    .unwrap();

    // M3: trigger 2026-07-25 + 3m -> due 2026-10-25, no visit -> Overdue (as of Nov 20)
    let (m3, cm3) = admit_at(&books, "m3", "Hal", "PerioMiss", NORTH);
    complete_trigger(&books, "m3-t1", &cm3, NORTH, "2026-07-25");
    patients::set_recall_plan(
        &books.db,
        &request("m3-plan", "hash"),
        &RecallPlan {
            patient_id: &m3,
            interval_months: Some(3),
            kind: RecallKind::PerioMaintenance,
            restart: false,
        },
    )
    .unwrap();

    set_day(&mut books, 2026, 11, 20);
    // Default period is LastMonth => October 2026!
    let report = run(&books, &READER, &ReportRequest::default()).unwrap();
    assert_eq!(report.name, "recall_completion");
    assert!(!report.drilled);
    assert_eq!(report.totals_drill.as_deref(), Some("all"));
    let period = report.period.as_ref().unwrap();
    assert_eq!(period.from, date("2026-10-01"));
    assert_eq!(period.to, date("2026-10-31"));

    // Prophy: 3 due, 2 completed, 1 overdue, 0 still due -> 2/3 = 6667 bps (66.7%)
    assert_eq!(report.rows.len(), 2);
    assert_eq!(report.rows[0].key, "prophy");
    assert_eq!(report.rows[0].drill.as_deref(), Some("kind:prophy"));
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Prophy".to_string()),
            Cell::Number(3),
            Cell::Number(2),
            Cell::Number(1),
            Cell::Number(0),
            Cell::Number(6667),
        ]
    );
    // Perio maintenance: 3 due, 1 completed, 2 overdue, 0 still due -> 1/3 = 3333 bps (33.3%)
    assert_eq!(report.rows[1].key, "perio_maintenance");
    assert_eq!(
        report.rows[1].drill.as_deref(),
        Some("kind:perio_maintenance")
    );
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Periodontal maintenance".to_string()),
            Cell::Number(3),
            Cell::Number(1),
            Cell::Number(2),
            Cell::Number(0),
            Cell::Number(3333),
        ]
    );
    // Totals: 6 due, 3 completed, 3 overdue, 0 still due -> 5000 bps (50.0%)
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(6),
            Cell::Number(3),
            Cell::Number(3),
            Cell::Number(0),
            Cell::Number(5000),
        ])
    );

    // Drill into kind:perio_maintenance: ties to summary counts and verifies month-end clamping
    let perio_drill = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("kind:perio_maintenance".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(perio_drill.drilled);
    assert_eq!(
        perio_drill.title,
        "Recall completion · Periodontal maintenance"
    );
    assert!(perio_drill.columns[0].phi);
    assert_eq!(perio_drill.rows.len(), 3);
    assert_eq!(perio_drill.rows[0].key, m2);
    assert_eq!(
        perio_drill.rows[0].cells,
        vec![
            Cell::Text("Gus PerioRestart".to_string()),
            Cell::Text("Periodontal maintenance".to_string()),
            Cell::Text("2026-10-15".to_string()),
            Cell::Empty,
            Cell::Text("Overdue".to_string()),
        ]
    );
    assert_eq!(perio_drill.rows[1].key, m3);
    assert_eq!(perio_drill.rows[2].key, m1);
    assert_eq!(
        perio_drill.rows[2].cells,
        vec![
            Cell::Text("Fay PerioClamp".to_string()),
            Cell::Text("Periodontal maintenance".to_string()),
            Cell::Text("2026-10-31".to_string()),
            Cell::Text("2026-10-28".to_string()),
            Cell::Text("Completed".to_string()),
        ]
    );

    // Drill into all ties to totals (6 rows) and writes patient read-audit rows
    let all_drill = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(all_drill.rows.len(), 6);
    assert_eq!(
        all_drill
            .rows
            .iter()
            .filter(|r| r.cells[4] == Cell::Text("Completed".to_string()))
            .count(),
        3
    );
    assert_eq!(
        all_drill
            .rows
            .iter()
            .filter(|r| r.cells[4] == Cell::Text("Overdue".to_string()))
            .count(),
        3
    );
    let audited: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(DISTINCT patient_id) FROM audit_event \
             WHERE action = 'recall_completion' AND target_table = 'patient' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited, 6);

    // Check "Due" status when due_date >= today (run mid-month on Oct 15 for Oct 1..31)
    set_day(&mut books, 2026, 10, 15);
    let mid_month = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            drill: Some("kind:perio_maintenance".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    // m2 due 2026-10-15 == today => "Due"; m3 due 2026-10-25 > today => "Due"; m1 completed Oct 28 => "Completed"
    assert_eq!(mid_month.rows[0].key, m2);
    assert_eq!(mid_month.rows[0].cells[4], Cell::Text("Due".to_string()));
    assert_eq!(mid_month.rows[1].key, m3);
    assert_eq!(mid_month.rows[1].cells[4], Cell::Text("Due".to_string()));
    assert_eq!(mid_month.rows[2].key, m1);
    assert_eq!(
        mid_month.rows[2].cells[4],
        Cell::Text("Completed".to_string())
    );
    // Keep unused variables checked
    assert_ne!(p1, p3);

    // True month-end clamping: 2026-08-31 + 3m clamps to 2026-11-30 (30-day month)
    let (clamp_p, clamp_c) = admit_at(&books, "mc", "Ivy", "NovClamp", NORTH);
    complete_trigger(&books, "mc-t1", &clamp_c, NORTH, "2026-08-31");
    patients::set_recall_plan(
        &books.db,
        &request("mc-plan", "hash"),
        &RecallPlan {
            patient_id: &clamp_p,
            interval_months: Some(3),
            kind: RecallKind::PerioMaintenance,
            restart: false,
        },
    )
    .unwrap();
    set_day(&mut books, 2026, 12, 5);
    let nov_drill = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            drill: Some("kind:perio_maintenance".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(nov_drill.rows.len(), 1);
    assert_eq!(nov_drill.rows[0].key, clamp_p);
    assert_eq!(
        nov_drill.rows[0].cells[2],
        Cell::Text("2026-11-30".to_string())
    );
    assert_eq!(
        nov_drill.rows[0].cells[4],
        Cell::Text("Overdue".to_string())
    );
}

#[test]
fn group_by_office_scopes_by_held_offices_permission_and_refuses_invalid_tokens() {
    let mut books = setup_recall_books();
    insert_prakari_chicago_office(&books.db);

    let (pn, cn) = admit_at(&books, "n1", "Nora", "North", NORTH);
    complete_trigger(&books, "n1-t1", &cn, NORTH, "2026-04-10");
    complete_trigger(&books, "n1-t2", &cn, NORTH, "2026-10-14");

    let (ps, cs) = admit_at(&books, "s1", "Sam", "South", SOUTH);
    complete_trigger(&books, "s1-t1", &cs, SOUTH, "2026-04-12");

    set_day(&mut books, 2026, 11, 20);

    let by_office = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("office".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        by_office.filters,
        vec![AppliedFilter {
            name: "group_by".to_string(),
            value: "office".to_string(),
            label: "By location".to_string(),
        }]
    );
    assert_eq!(by_office.rows.len(), 2);
    assert_eq!(by_office.totals.as_ref().unwrap()[1], Cell::Number(2));
    assert_eq!(by_office.totals.as_ref().unwrap()[2], Cell::Number(1));
    assert_eq!(by_office.totals.as_ref().unwrap()[3], Cell::Number(1));
    assert_eq!(by_office.totals.as_ref().unwrap()[5], Cell::Number(5000));

    // Drill into Chicago office
    let chicago_drill = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some(format!("office:{SOUTH}")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(chicago_drill.rows.len(), 1);
    assert_eq!(chicago_drill.rows[0].key, ps);
    assert_eq!(
        chicago_drill.rows[0].cells[4],
        Cell::Text("Overdue".to_string())
    );

    // NORTH_ONLY reader with ReportProduction sees only NORTH patient
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let held_drill = run(
        &books,
        &north_reader,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(held_drill.rows.len(), 1);
    assert_eq!(held_drill.rows[0].key, pn);

    // Office filter narrows to NORTH
    let north_filtered = run(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(NORTH.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(north_filtered.totals.as_ref().unwrap()[1], Cell::Number(1));
    assert_eq!(north_filtered.totals.as_ref().unwrap()[2], Cell::Number(1));
    assert_eq!(
        north_filtered.totals.as_ref().unwrap()[5],
        Cell::Number(10_000)
    );

    // Permission check: Financial-only reader gets NotFound
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    assert!(matches!(
        run(
            &books,
            &Reader {
                user_id: FINANCIAL_ONLY
            },
            &ReportRequest::default()
        ),
        Err(ReportError::NotFound)
    ));

    // Invalid group_by and drill tokens
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("provider".to_string()),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::Invalid("group_by"))
    ));
    for bad in ["", "bogus", "kind:other", "office:", "prophy"] {
        assert!(
            matches!(
                run(
                    &books,
                    &READER,
                    &ReportRequest {
                        drill: Some(bad.to_string()),
                        ..ReportRequest::default()
                    }
                ),
                Err(ReportError::Invalid("drill"))
            ),
            "expected Invalid(drill) for {bad:?}"
        );
    }
}
