use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, EobLine, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{Cell, ColumnKind, Filter, Report, ReportError, ReportRequest, Row};
use prakari::schedule::{self, NewAppointment, ResourceSegment, TypedBooking};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const HANA: &str = "01JA0000000000000000000711";
const CHAIR_1: &str = "01JA0000000000000000000701";
const CHAIR_2: &str = "01JA0000000000000000000702";
const SOUTH_CHAIR: &str = "01JA0000000000000000000703";
const DENTIST_TYPE: &str = "01JA0000000000000000000705";
const CARRIER: &str = "01JA0000000000000000000720";
const PLAN: &str = "01JA0000000000000000000721";
const COVERAGE: &str = "01JA0000000000000000000722";
const NORTH_ONLY: &str = "01JA0000000000000000000791";
const ASSOCIATE_ONLY: &str = "01JA0000000000000000000792";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000793";
const NO_PHI_EXPORT: &str = "01JA0000000000000000000794";
const WITH_PHI_EXPORT: &str = "01JA0000000000000000000795";
const REPORT_NAME: &str = "provider_productivity";

fn at_noon(books: &mut Books, on: &str) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn set_provider_role(db: &prakari::db::Db, id: &str, name: &str, role: &str) {
    execute(
        db,
        "UPDATE provider SET name = ?1, provider_role = ?2 WHERE id = ?3",
        [name, role, id],
    );
}

fn insert_provider_with_role(db: &prakari::db::Db, id: &str, name: &str, role: &str) {
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, name, role],
    );
}

fn add_hours(
    books: &Books,
    office_id: &str,
    operatory_id: &str,
    provider_id: Option<&str>,
    weekday: i64,
    start_time: &str,
    end_time: &str,
) {
    insert_prakari_availability_rule(
        &books.db,
        &WeeklyRule {
            office_id,
            provider_id,
            operatory_id: provider_id.is_none().then_some(operatory_id),
            weekday,
            start_time,
            end_time,
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
}

struct BlockoutSpec<'a> {
    cmd_id: &'a str,
    key: &'a str,
    office_id: &'a str,
    role: &'a str,
    provider_id: &'a str,
    starts_local: &'a str,
    ends_local: &'a str,
    released: bool,
}

fn add_blockout(books: &Books, spec: &BlockoutSpec<'_>) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'create_blockout', ?3, ?3, '', '2026-10-08T00:00:00.000Z')",
        [spec.cmd_id, PRAKARI_ACTOR, spec.key],
    );
    let range = prakari::local_time::resolve_range(
        &books.db,
        spec.office_id,
        &LocalRange {
            starts_local: Some(spec.starts_local),
            ends_local: Some(spec.ends_local),
            start_utc_offset: None,
            end_utc_offset: None,
        },
    )
    .unwrap();
    if spec.released {
        execute(
            &books.db,
            "INSERT INTO resource_reservation \
             (office_id, role, provider_id, starts_at, ends_at, released_at, created_command_id, released_command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, '2026-10-08T16:00:00.000Z', ?6, ?6)",
            [
                spec.office_id,
                spec.role,
                spec.provider_id,
                &prakari::dates::instant_text(range.starts_at),
                &prakari::dates::instant_text(range.ends_at),
                spec.cmd_id,
            ],
        );
    } else {
        execute(
            &books.db,
            "INSERT INTO resource_reservation \
             (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            [
                spec.office_id,
                spec.role,
                spec.provider_id,
                &prakari::dates::instant_text(range.starts_at),
                &prakari::dates::instant_text(range.ends_at),
                spec.cmd_id,
            ],
        );
    }
}

struct VisitSpec<'a> {
    key: &'a str,
    patient_id: &'a str,
    office_id: &'a str,
    operatory_id: &'a str,
    dentist_id: Option<&'a str>,
    hygienist_id: Option<&'a str>,
    on: &'a str,
    from: &'a str,
    to: &'a str,
}

fn book_and_complete(books: &Books, spec: &VisitSpec<'_>) -> String {
    let starts = format!("{}T{}:00", spec.on, spec.from);
    let ends = format!("{}T{}:00", spec.on, spec.to);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let seg = |resource_id| ResourceSegment { resource_id, range };
    let appointment_id = schedule::book_appointment(
        &books.db,
        &request(spec.key, spec.key),
        &NewAppointment {
            patient_id: spec.patient_id,
            office_id: spec.office_id,
            visit: range,
            operatory: Some(seg(spec.operatory_id)),
            dentist: spec.dentist_id.map(seg),
            hygienist: spec.hygienist_id.map(seg),
            appointment_type_id: None,
        },
    )
    .unwrap_or_else(|err| panic!("{}: {err:?}", spec.key))
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appointment_id],
    );
    appointment_id
}

struct ChargeSpec<'a> {
    key: &'a str,
    chart_id: &'a str,
    provider_id: &'a str,
    office_id: &'a str,
    on: &'a str,
    fee_cents: i64,
    appointment_id: Option<&'a str>,
}

fn post_procedure_charge(books: &Books, spec: &ChargeSpec<'_>) -> String {
    set_practice_fee(&books.db, spec.fee_cents);
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(
            &format!("{}-complete", spec.key),
            &format!("{}-complete", spec.key),
        ),
        &CompletedProcedure {
            chart_id: spec.chart_id,
            procedure_code_id: CODE,
            service_date: date(spec.on),
            provider_id: spec.provider_id,
            office_id: spec.office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: spec.appointment_id,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        &books.db,
        &request(
            &format!("{}-charge", spec.key),
            &format!("{}-charge", spec.key),
        ),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn insure_chart(books: &Books, chart_id: &str, subscriber_person_id: &str) {
    execute(
        &books.db,
        "INSERT OR IGNORE INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT OR IGNORE INTO insurance_plan (id, practice_id, carrier_id, name) \
         VALUES (?1, ?2, ?3, 'PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT OR IGNORE INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, chart_id, PLAN, subscriber_person_id],
    );
    file_billing_identifiers(&books.db);
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn post_write_off(
    books: &Books,
    key: &str,
    chart_id: &str,
    procedure_id: &str,
    fee_cents: i64,
    write_off_cents: i64,
) {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), &format!("{key}-claim")),
        &NewClaim {
            chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), &format!("{key}-submit")),
        &claim_id,
    )
    .unwrap();
    let allowed = fee_cents - write_off_cents;
    claims::adjudicate_claim(
        &books.db,
        &request(&format!("{key}-eob"), &format!("{key}-eob")),
        &claim_id,
        &[EobLine {
            procedure_id,
            allowed_cents: allowed,
            write_off_cents,
            insurer_cents: allowed / 2,
            patient_cents: allowed - allowed / 2,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
}

fn run(books: &Books, reader: &Reader, req: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, REPORT_NAME, req)
}

fn row_by_key<'a>(report: &'a Report, key: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("row {key:?} not found in {:?}", report.rows))
}

fn cell_at<'a>(report: &'a Report, row: &'a Row, col_key: &str) -> &'a Cell {
    let idx = report
        .columns
        .iter()
        .position(|c| c.key == col_key)
        .unwrap_or_else(|| panic!("column {col_key:?} not found"));
    &row.cells[idx]
}

fn total_at<'a>(report: &'a Report, col_key: &str) -> &'a Cell {
    let idx = report
        .columns
        .iter()
        .position(|c| c.key == col_key)
        .unwrap_or_else(|| panic!("column {col_key:?} not found"));
    &report.totals.as_ref().unwrap()[idx]
}

#[test]
fn catalog_definition_and_permission_enforcement() {
    let def = REPORTS
        .iter()
        .find(|def| def.name == REPORT_NAME)
        .expect("provider_productivity registered in REPORTS");
    assert_eq!(def.key, '6');
    assert_eq!(def.group.name(), "production");
    assert_eq!(def.permission, Permission::ReportProduction);
    assert_eq!(def.row_audit_table, Some("patient"));
    assert_eq!(def.filters, &[Filter::GroupBy, Filter::Provider]);
    assert_eq!(
        def.group_by.iter().map(|o| o.value).collect::<Vec<&str>>(),
        vec!["provider", "role", "office_provider", "month"]
    );

    let books = books();
    limited_reader(
        &books,
        ASSOCIATE_ONLY,
        Permission::ReportOwnProduction,
        None,
    );
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let req = ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-10-31")),
        ..ReportRequest::default()
    };
    for denied_user in [ASSOCIATE_ONLY, FINANCIAL_ONLY] {
        let reader = Reader {
            user_id: denied_user,
        };
        assert!(matches!(
            run(&books, &reader, &req),
            Err(ReportError::NotFound)
        ));
        let denied_count: i64 = books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = ?1 AND action = ?2 AND outcome = 'denied' \
                   AND permission = 'report.production'",
                [denied_user, REPORT_NAME],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(denied_count, 1);
    }
}

#[test]
fn dentists_vs_hygienists_grouping_provider_filter_and_reconciliation_with_production() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_provider_with_role(&books.db, RAO, "Dr. Rao", "dentist");
    insert_provider_with_role(&books.db, HANA, "Hana Hygienist", "hygienist");
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_operatory(&books.db, CHAIR_2, NORTH);
    for prov in [GRACE, RAO, HANA] {
        insert_prakari_provider_office(&books.db, prov, NORTH, "2026-01-01", None);
    }
    // Thursday 2026-10-08 (weekday = 4):
    // Operatory open 08:00-17:00
    // Dr. Grace: 08:00-16:00 (8h = 480m -> 1.0 full clinical day)
    // Dr. Rao:   08:00-12:00 (4h = 240m -> 0.5 half clinical day)
    // Hana:      09:00-15:00 (6h = 360m -> 1.0 full clinical day)
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_2, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "08:00", "16:00");
    add_hours(&books, NORTH, CHAIR_1, Some(RAO), 4, "08:00", "12:00");
    add_hours(&books, NORTH, CHAIR_1, Some(HANA), 4, "09:00", "15:00");

    at_noon(&mut books, "2026-10-08");
    insure_chart(&books, &books.chart_id, &books.person_id);

    // Grace sees main patient for 2h (09:00-11:00), crown $1,450 gross - $270 write-off = $1,180 net.
    let v_grace = book_and_complete(
        &books,
        &VisitSpec {
            key: "v-grace",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "09:00",
            to: "11:00",
        },
    );
    let p_grace = post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "p-grace",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 145_000,
            appointment_id: Some(&v_grace),
        },
    );
    post_write_off(
        &books,
        "wo-grace",
        &books.chart_id,
        &p_grace,
        145_000,
        27_000,
    );

    // Rao sees patient 2 for 1h (08:00-09:00), $600 gross / $600 net.
    let (p2_id, _) = new_patient(&books.db, "pat2", "Omar", "Ortiz");
    let p2_chart: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1",
            [&p2_id],
            |r| r.get(0),
        )
        .unwrap();
    let v_rao = book_and_complete(
        &books,
        &VisitSpec {
            key: "v-rao",
            patient_id: &p2_id,
            office_id: NORTH,
            operatory_id: CHAIR_2,
            dentist_id: Some(RAO),
            hygienist_id: None,
            on: "2026-10-08",
            from: "08:00",
            to: "09:00",
        },
    );
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "p-rao",
            chart_id: &p2_chart,
            provider_id: RAO,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 60_000,
            appointment_id: Some(&v_rao),
        },
    );

    // Hana sees patient 3 for 1h (09:00-10:00), $300 gross / $300 net.
    let (p3_id, _) = new_patient(&books.db, "pat3", "Nora", "Nolan");
    let p3_chart: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1",
            [&p3_id],
            |r| r.get(0),
        )
        .unwrap();
    let v_hana = book_and_complete(
        &books,
        &VisitSpec {
            key: "v-hana",
            patient_id: &p3_id,
            office_id: NORTH,
            operatory_id: CHAIR_2,
            dentist_id: None,
            hygienist_id: Some(HANA),
            on: "2026-10-08",
            from: "09:00",
            to: "10:00",
        },
    );
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "p-hana",
            chart_id: &p3_chart,
            provider_id: HANA,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 30_000,
            appointment_id: Some(&v_hana),
        },
    );

    let req = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        ..ReportRequest::default()
    };

    // 1. Default grouping = provider
    let by_provider = run(&books, &READER, &req).unwrap();
    assert!(!by_provider.drilled);
    assert_eq!(by_provider.totals_drill.as_deref(), Some("all"));
    assert_eq!(by_provider.rows.len(), 3);

    let grace = row_by_key(&by_provider, GRACE);
    assert_eq!(
        cell_at(&by_provider, grace, "provider"),
        &Cell::Text("Dr. Grace".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, grace, "role"),
        &Cell::Text("Dentist".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, grace, "available_hours"),
        &Cell::Text("8.00".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, grace, "occupied_hours"),
        &Cell::Text("2.00".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, grace, "completed_visits"),
        &Cell::Number(1)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "gross_production"),
        &Cell::Number(145_000)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "net_production"),
        &Cell::Number(118_000)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "net_per_available_hour"),
        &Cell::Number(14_750)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "net_per_occupied_hour"),
        &Cell::Number(59_000)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "net_per_visit"),
        &Cell::Number(118_000)
    );
    assert_eq!(
        cell_at(&by_provider, grace, "net_per_clinical_day"),
        &Cell::Number(118_000)
    );

    let rao = row_by_key(&by_provider, RAO);
    assert_eq!(
        cell_at(&by_provider, rao, "available_hours"),
        &Cell::Text("4.00".to_string())
    );
    // 4.00h = 0.5 clinical day => $600 / 0.5 = $1,200/day
    assert_eq!(
        cell_at(&by_provider, rao, "net_per_clinical_day"),
        &Cell::Number(120_000)
    );

    let hana = row_by_key(&by_provider, HANA);
    assert_eq!(
        cell_at(&by_provider, hana, "role"),
        &Cell::Text("Hygienist".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, hana, "available_hours"),
        &Cell::Text("6.00".to_string())
    );
    assert_eq!(
        cell_at(&by_provider, hana, "net_per_available_hour"),
        &Cell::Number(5_000)
    );
    assert_eq!(
        cell_at(&by_provider, hana, "net_per_clinical_day"),
        &Cell::Number(30_000)
    );

    // Reconcile totals against `production` report to the exact cent.
    let prod = catalog::run_report(&books.db, &READER, "production", &req).unwrap();
    let prod_gross = prod.totals.as_ref().unwrap()[1].clone();
    let prod_net = prod.totals.as_ref().unwrap()[3].clone();
    assert_eq!(total_at(&by_provider, "gross_production"), &prod_gross);
    assert_eq!(total_at(&by_provider, "net_production"), &prod_net);
    assert_eq!(
        total_at(&by_provider, "gross_production"),
        &Cell::Number(235_000)
    );
    assert_eq!(
        total_at(&by_provider, "net_production"),
        &Cell::Number(208_000)
    );

    // 2. group_by = role (Dentists, Hygienists, Practice Total)
    let by_role = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("role".to_string()),
            ..req.clone()
        },
    )
    .unwrap();
    assert_eq!(
        by_role
            .rows
            .iter()
            .map(|r| (r.key.as_str(), r.cells[0].clone()))
            .collect::<Vec<_>>(),
        vec![
            ("dentist", Cell::Text("Dentists".to_string())),
            ("hygienist", Cell::Text("Hygienists".to_string())),
        ]
    );
    assert_eq!(
        by_role.totals.as_ref().unwrap()[0],
        Cell::Text("Practice Total".to_string())
    );
    let dentists = row_by_key(&by_role, "dentist");
    // Dentists: 8h + 4h = 12h available, 2h + 1h = 3h occupied, 2 visits, $2,050 gross, $1,780 net
    // Clinical days: 1.0 + 0.5 = 1.5 days => 178_000 * 2 / 3 = 118_666.666 -> 118_667
    assert_eq!(
        cell_at(&by_role, dentists, "available_hours"),
        &Cell::Text("12.00".to_string())
    );
    assert_eq!(
        cell_at(&by_role, dentists, "occupied_hours"),
        &Cell::Text("3.00".to_string())
    );
    assert_eq!(
        cell_at(&by_role, dentists, "completed_visits"),
        &Cell::Number(2)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "gross_production"),
        &Cell::Number(205_000)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "net_production"),
        &Cell::Number(178_000)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "net_per_available_hour"),
        &Cell::Number(14_833)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "net_per_occupied_hour"),
        &Cell::Number(59_333)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "net_per_visit"),
        &Cell::Number(89_000)
    );
    assert_eq!(
        cell_at(&by_role, dentists, "net_per_clinical_day"),
        &Cell::Number(118_667)
    );

    // Practice Total: 18h available, 4h occupied, 3 visits, 2.5 clinical days (5 half-days)
    // Net / clinical day = 208_000 * 2 / 5 = 83_200
    assert_eq!(
        total_at(&by_role, "available_hours"),
        &Cell::Text("18.00".to_string())
    );
    assert_eq!(
        total_at(&by_role, "occupied_hours"),
        &Cell::Text("4.00".to_string())
    );
    assert_eq!(total_at(&by_role, "completed_visits"), &Cell::Number(3));
    assert_eq!(total_at(&by_role, "net_production"), &Cell::Number(208_000));
    assert_eq!(
        total_at(&by_role, "net_per_clinical_day"),
        &Cell::Number(83_200)
    );

    // 3. Filter::Provider narrows rows & totals cleanly
    let filtered = run(
        &books,
        &READER,
        &ReportRequest {
            provider_id: Some(HANA.to_string()),
            ..req
        },
    )
    .unwrap();
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].key, HANA);
    assert_eq!(total_at(&filtered, "net_production"), &Cell::Number(30_000));
    assert!(
        filtered
            .filters
            .iter()
            .any(|f| f.name == "provider_id" && f.value == HANA && f.label == "Hana Hygienist")
    );
}

#[test]
fn unreleased_vs_released_blockouts_and_full_vs_half_clinical_days() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    // Thu Oct 8 (4), Fri Oct 9 (5), Sat Oct 10 (6): 08:00-16:00 (480 min each)
    for wd in [4, 5, 6] {
        add_hours(&books, NORTH, CHAIR_1, None, wd, "08:00", "17:00");
        add_hours(&books, NORTH, CHAIR_1, Some(GRACE), wd, "08:00", "16:00");
    }
    // Office closed on Saturday Oct 10 -> contributes 0 available hours and 0 clinical days.
    let close_cmd = "01JA00000000000000000007C1";
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'add_office_closure', 'close-sat', 'close-sat', '', '2026-10-08T00:00:00.000Z')",
        [close_cmd, PRAKARI_ACTOR],
    );
    execute(
        &books.db,
        "INSERT INTO office_closure (office_id, on_date, name, command_id) \
         VALUES (?1, '2026-10-10', 'Holiday', ?2)",
        [NORTH, close_cmd],
    );
    // Thu Oct 8: unreleased 2h blockout (10:00-12:00) + released 2h blockout (13:00-15:00).
    // Net available on Thu = 480 - 120 = 360 min (6.00h > 4h => 1.0 full clinical day).
    add_blockout(
        &books,
        &BlockoutSpec {
            cmd_id: "01JA0000000000000000000B11",
            key: "blk-unrel-thu",
            office_id: NORTH,
            role: "dentist",
            provider_id: GRACE,
            starts_local: "2026-10-08T10:00:00",
            ends_local: "2026-10-08T12:00:00",
            released: false,
        },
    );
    add_blockout(
        &books,
        &BlockoutSpec {
            cmd_id: "01JA0000000000000000000B12",
            key: "blk-rel-thu",
            office_id: NORTH,
            role: "dentist",
            provider_id: GRACE,
            starts_local: "2026-10-08T13:00:00",
            ends_local: "2026-10-08T15:00:00",
            released: true,
        },
    );
    // Fri Oct 9: unreleased 4h blockout (12:00-16:00).
    // Net available on Fri = 480 - 240 = 240 min (4.00h <= 4h => 0.5 half clinical day).
    add_blockout(
        &books,
        &BlockoutSpec {
            cmd_id: "01JA0000000000000000000B13",
            key: "blk-unrel-fri",
            office_id: NORTH,
            role: "dentist",
            provider_id: GRACE,
            starts_local: "2026-10-09T12:00:00",
            ends_local: "2026-10-09T16:00:00",
            released: false,
        },
    );

    at_noon(&mut books, "2026-10-08");
    let v1 = book_and_complete(
        &books,
        &VisitSpec {
            key: "v-thu",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "08:00",
            to: "09:00",
        },
    );
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "p-thu",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 100_000,
            appointment_id: Some(&v1),
        },
    );

    let report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-10-08")),
            to: Some(date("2026-10-10")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let row = row_by_key(&report, GRACE);
    // Total available = 360 + 240 + 0 = 600 min = 10.00 hrs.
    // Total clinical days = 1.0 + 0.5 + 0.0 = 1.5 days (3 half-days).
    // Net prod / avail hr = 100_000 / 10 = 10_000 ($100.00).
    // Net prod / clinical day = 100_000 * 2 / 3 = 66_666.666 -> 66_667 ($666.67).
    assert_eq!(
        cell_at(&report, row, "available_hours"),
        &Cell::Text("10.00".to_string())
    );
    assert_eq!(
        cell_at(&report, row, "net_per_available_hour"),
        &Cell::Number(10_000)
    );
    assert_eq!(
        cell_at(&report, row, "net_per_clinical_day"),
        &Cell::Number(66_667)
    );
}

#[test]
fn overlapping_double_booked_appointments_merge_cleanly_for_occupied_hours() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_operatory(&books.db, CHAIR_2, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_2, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "08:00", "17:00");
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Crown', '#2266aa', 'dentist', 60)",
        [DENTIST_TYPE, PRAKARI_PRACTICE],
    );

    at_noon(&mut books, "2026-10-08");
    // Appointment 1: 09:00-10:00 in CHAIR_1
    let v1 = book_and_complete(
        &books,
        &VisitSpec {
            key: "db-v1",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "09:00",
            to: "10:00",
        },
    );
    // Appointment 2: 09:30-10:30 in CHAIR_2 (double-booked Dr. Grace via real override!)
    let (p2_id, _) = new_patient(&books.db, "db-pat2", "Lena", "Lee");
    let v2 = schedule::book_typed_appointment(
        &books.db,
        &request("db-v2", "db-v2"),
        &TypedBooking {
            patient_id: &p2_id,
            office_id: NORTH,
            appointment_type_id: DENTIST_TYPE,
            starts_local: "2026-10-08T09:30:00",
            minutes: 60,
            operatory_id: CHAIR_2,
            provider_id: GRACE,
            exam_dentist_id: None,
            double_booking_override: Some("Emergency overlap"),
        },
    )
    .unwrap()
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&v2],
    );

    // Appointment 3: non-overlapping 11:00-11:45 (45 min) in CHAIR_1
    let (p3_id, _) = new_patient(&books.db, "db-pat3", "Milo", "Mann");
    let _v3 = book_and_complete(
        &books,
        &VisitSpec {
            key: "db-v3",
            patient_id: &p3_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "11:00",
            to: "11:45",
        },
    );

    // Appointment 4: cancelled 13:00-14:00 (must NOT count in occupied hours or visits)
    let (p4_id, _) = new_patient(&books.db, "db-pat4", "Nadia", "Ness");
    let cancelled = schedule::book_appointment(
        &books.db,
        &request("db-v4-book", "db-v4-book"),
        &NewAppointment {
            patient_id: &p4_id,
            office_id: NORTH,
            visit: LocalRange {
                starts_local: Some("2026-10-08T13:00:00"),
                ends_local: Some("2026-10-08T14:00:00"),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_1,
                range: LocalRange {
                    starts_local: Some("2026-10-08T13:00:00"),
                    ends_local: Some("2026-10-08T14:00:00"),
                    start_utc_offset: None,
                    end_utc_offset: None,
                },
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: LocalRange {
                    starts_local: Some("2026-10-08T13:00:00"),
                    ends_local: Some("2026-10-08T14:00:00"),
                    start_utc_offset: None,
                    end_utc_offset: None,
                },
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    schedule::cancel_appointment(
        &books.db,
        &request("db-v4-cancel", "db-v4-cancel"),
        &cancelled,
    )
    .unwrap();

    // Post $900 net production on v1.
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "db-p1",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 90_000,
            appointment_id: Some(&v1),
        },
    );

    let report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-10-08")),
            to: Some(date("2026-10-08")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let row = row_by_key(&report, GRACE);
    // Merged occupied = [09:00, 10:30] (90m) + [11:00, 11:45] (45m) = 135m = 2.25 hrs
    // (unmerged would be 165m = 2.75 hrs!).
    // Completed visits = 3 (v1, v2, v3; cancelled excluded).
    // Net / occupied hr = 90_000 * 60 / 135 = 40_000 ($400.00).
    // Net / visit = 90_000 / 3 = 30_000 ($300.00).
    assert_eq!(
        cell_at(&report, row, "occupied_hours"),
        &Cell::Text("2.25".to_string())
    );
    assert_eq!(cell_at(&report, row, "completed_visits"), &Cell::Number(3));
    assert_eq!(
        cell_at(&report, row, "net_per_occupied_hour"),
        &Cell::Number(40_000)
    );
    assert_eq!(
        cell_at(&report, row, "net_per_visit"),
        &Cell::Number(30_000)
    );
}

#[test]
fn non_divisible_cent_and_rate_rounding_and_dst_utc_elapsed_hours() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    // Sunday 2026-03-08 (weekday = 0) is US DST spring-forward in America/Denver (02:00 -> 03:00).
    // Local 01:00-04:00 is 2.00 elapsed UTC hours (120 min), NOT 3.00 hours!
    add_hours(&books, NORTH, CHAIR_1, None, 0, "01:00", "05:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 0, "01:00", "04:00");

    // Thursday 2026-03-12 (weekday = 4): 09:00-09:40 (40 min = 0.67h displayed, 0.5 clinical day).
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "09:00", "09:40");

    // Test 1: DST spring-forward day alone -> 2.00 available hours (120 min), 0.5 clinical day.
    at_noon(&mut books, "2026-03-08");
    let dst_report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-03-08")),
            to: Some(date("2026-03-08")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let dst_row = row_by_key(&dst_report, GRACE);
    assert_eq!(
        cell_at(&dst_report, dst_row, "available_hours"),
        &Cell::Text("2.00".to_string())
    );
    assert_eq!(
        cell_at(&dst_report, dst_row, "occupied_hours"),
        &Cell::Text("0.00".to_string())
    );
    assert_eq!(
        cell_at(&dst_report, dst_row, "net_per_occupied_hour"),
        &Cell::Empty
    );
    assert_eq!(cell_at(&dst_report, dst_row, "net_per_visit"), &Cell::Empty);

    // Test 2: Non-divisible $33.33 across 40 available min, 20 occupied min, 3 visits.
    at_noon(&mut books, "2026-03-12");
    let v1 = book_and_complete(
        &books,
        &VisitSpec {
            key: "rnd-v1",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-03-12",
            from: "09:00",
            to: "09:07",
        },
    );
    let (p2_id, _) = new_patient(&books.db, "rnd-p2", "Ada", "Able");
    let _v2 = book_and_complete(
        &books,
        &VisitSpec {
            key: "rnd-v2",
            patient_id: &p2_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-03-12",
            from: "09:10",
            to: "09:17",
        },
    );
    let (p3_id, _) = new_patient(&books.db, "rnd-p3", "Ben", "Bell");
    let _v3 = book_and_complete(
        &books,
        &VisitSpec {
            key: "rnd-v3",
            patient_id: &p3_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-03-12",
            from: "09:20",
            to: "09:26",
        },
    );
    // Occupied = 7 + 7 + 6 = 20 min (displayed "0.33").
    // Charge $33.33 (3_333 cents) -> exact:
    //   Net / avail hr    = 3_333 * 60 / 40 = 4_999.5 -> 5_000 ($50.00, exact half rounds UP!)
    //   Net / occupied hr = 3_333 * 60 / 20 = 9_999   ($99.99, NOT divided by rounded 0.33!)
    //   Net / visit       = 3_333 / 3 = 1_111         ($11.11)
    //   Net / clinical day = 3_333 * 2 / 1 = 6_666    ($66.66)
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "rnd-c1",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-03-12",
            fee_cents: 3_333,
            appointment_id: Some(&v1),
        },
    );
    let rnd_report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-03-12")),
            to: Some(date("2026-03-12")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let rnd_row = row_by_key(&rnd_report, GRACE);
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "available_hours"),
        &Cell::Text("0.67".to_string())
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "occupied_hours"),
        &Cell::Text("0.33".to_string())
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "completed_visits"),
        &Cell::Number(3)
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "net_per_available_hour"),
        &Cell::Number(5_000)
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "net_per_occupied_hour"),
        &Cell::Number(9_999)
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "net_per_visit"),
        &Cell::Number(1_111)
    );
    assert_eq!(
        cell_at(&rnd_report, rnd_row, "net_per_clinical_day"),
        &Cell::Number(6_666)
    );
}

#[test]
fn multi_office_scoping_office_provider_and_month_groupings() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_operatory(&books.db, SOUTH_CHAIR, SOUTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, GRACE, SOUTH, "2026-01-01", None);

    // North open Thursdays (4): 08:00-14:00 (6h -> 1.0 full day)
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "08:00", "14:00");
    // South open Fridays (5): 09:00-13:00 (4h -> 0.5 half day)
    add_hours(&books, SOUTH, SOUTH_CHAIR, None, 5, "08:00", "17:00");
    add_hours(&books, SOUTH, SOUTH_CHAIR, Some(GRACE), 5, "09:00", "13:00");

    // Oct 8 (Thu, North): $1,000
    at_noon(&mut books, "2026-10-08");
    let v_north = book_and_complete(
        &books,
        &VisitSpec {
            key: "mo-north",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "09:00",
            to: "10:00",
        },
    );
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "mo-p-north",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 100_000,
            appointment_id: Some(&v_north),
        },
    );

    // Nov 6 (Fri, South): $800
    at_noon(&mut books, "2026-11-06");
    let v_south = book_and_complete(
        &books,
        &VisitSpec {
            key: "mo-south",
            patient_id: &books.patient_id,
            office_id: SOUTH,
            operatory_id: SOUTH_CHAIR,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-11-06",
            from: "10:00",
            to: "11:00",
        },
    );
    post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "mo-p-south",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: SOUTH,
            on: "2026-11-06",
            fee_cents: 80_000,
            appointment_id: Some(&v_south),
        },
    );

    let span = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-11-06")),
        ..ReportRequest::default()
    };

    // 1. office_provider grouping shows both offices separately.
    let by_op = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("office_provider".to_string()),
            ..span.clone()
        },
    )
    .unwrap();
    assert_eq!(by_op.rows.len(), 2);
    let north_row = row_by_key(&by_op, &format!("{NORTH}:{GRACE}"));
    let south_row = row_by_key(&by_op, &format!("{SOUTH}:{GRACE}"));
    assert_eq!(
        cell_at(&by_op, north_row, "net_production"),
        &Cell::Number(100_000)
    );
    assert_eq!(
        cell_at(&by_op, south_row, "net_production"),
        &Cell::Number(80_000)
    );
    assert_eq!(total_at(&by_op, "net_production"), &Cell::Number(180_000));

    // 2. month grouping separates 2026-10 and 2026-11.
    let by_month = run(
        &books,
        &READER,
        &ReportRequest {
            group_by: Some("month".to_string()),
            ..span.clone()
        },
    )
    .unwrap();
    assert_eq!(by_month.rows.len(), 2);
    assert_eq!(
        cell_at(
            &by_month,
            row_by_key(&by_month, "2026-10"),
            "net_production"
        ),
        &Cell::Number(100_000)
    );
    assert_eq!(
        cell_at(
            &by_month,
            row_by_key(&by_month, "2026-11"),
            "net_production"
        ),
        &Cell::Number(80_000)
    );

    // 3. Explicit office_id filter scopes to South only.
    let south_only = run(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..span.clone()
        },
    )
    .unwrap();
    assert_eq!(south_only.rows.len(), 1);
    assert_eq!(
        total_at(&south_only, "net_production"),
        &Cell::Number(80_000)
    );
    assert_eq!(total_at(&south_only, "completed_visits"), &Cell::Number(1));

    // 4. Reader holding ReportProduction at North only never sees South data.
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let scoped = run(&books, &north_reader, &span).unwrap();
    assert_eq!(total_at(&scoped, "net_production"), &Cell::Number(100_000));
    assert_eq!(total_at(&scoped, "completed_visits"), &Cell::Number(1));

    // Asking explicitly for unheld South returns empty rows (no existence leak).
    let unheld = run(
        &books,
        &north_reader,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..span
        },
    )
    .unwrap();
    assert!(unheld.rows.is_empty());
    assert_eq!(total_at(&unheld, "net_production"), &Cell::Number(0));
}

#[test]
fn drill_tie_out_patient_read_audit_csv_phi_and_invalid_tokens() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_provider_with_role(&books.db, HANA, "Hana Hygienist", "hygienist");
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_operatory(&books.db, CHAIR_2, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, HANA, NORTH, "2026-01-01", None);
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_2, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "08:00", "16:00");
    add_hours(&books, NORTH, CHAIR_1, Some(HANA), 4, "08:00", "16:00");

    at_noon(&mut books, "2026-10-08");
    insure_chart(&books, &books.chart_id, &books.person_id);
    // Charged visit for Grace ($1,450 gross, $270 write-off -> $1,180 net)
    let v1 = book_and_complete(
        &books,
        &VisitSpec {
            key: "dr-v1",
            patient_id: &books.patient_id,
            office_id: NORTH,
            operatory_id: CHAIR_1,
            dentist_id: Some(GRACE),
            hygienist_id: None,
            on: "2026-10-08",
            from: "09:00",
            to: "10:00",
        },
    );
    let p1 = post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "dr-p1",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 145_000,
            appointment_id: Some(&v1),
        },
    );
    post_write_off(&books, "dr-wo1", &books.chart_id, &p1, 145_000, 27_000);

    // Uncharged $0 completed hygiene visit for Hana (patient 2 still shows in drill & gets audited!)
    let (p2_id, _) = new_patient(&books.db, "dr-pat2", "Clara", "Cole");
    let _v2 = book_and_complete(
        &books,
        &VisitSpec {
            key: "dr-v2",
            patient_id: &p2_id,
            office_id: NORTH,
            operatory_id: CHAIR_2,
            dentist_id: None,
            hygienist_id: Some(HANA),
            on: "2026-10-08",
            from: "10:00",
            to: "11:00",
        },
    );

    let base = ReportRequest {
        from: Some(date("2026-10-08")),
        to: Some(date("2026-10-08")),
        ..ReportRequest::default()
    };

    // Verify drill tie-out across every grouping mode + totals_drill ("all").
    for group_by in ["provider", "role", "office_provider", "month"] {
        let summary = run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some(group_by.to_string()),
                ..base.clone()
            },
        )
        .unwrap();
        assert_eq!(summary.totals_drill.as_deref(), Some("all"));
        for row in &summary.rows {
            let token = row
                .drill
                .as_ref()
                .expect("every summary row has a drill token");
            let drilled = run(
                &books,
                &READER,
                &ReportRequest {
                    drill: Some(token.clone()),
                    ..base.clone()
                },
            )
            .unwrap();
            assert!(drilled.drilled);
            assert_eq!(drilled.totals_drill, None);
            assert_eq!(
                total_at(&drilled, "gross_production"),
                cell_at(&summary, row, "gross_production"),
                "gross tie-out for {group_by} {token}"
            );
            assert_eq!(
                total_at(&drilled, "net_production"),
                cell_at(&summary, row, "net_production"),
                "net tie-out for {group_by} {token}"
            );
            let patient_col = drilled
                .columns
                .iter()
                .find(|c| c.key == "patient")
                .expect("patient column on drill");
            assert!(patient_col.phi);
            assert!(drilled.rows.iter().all(|r| r.patient_id.is_some()));
        }
    }

    // Drill "all" includes both patients, ties to summary totals, and writes patient read-audit rows.
    let all_drill = run(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..base.clone()
        },
    )
    .unwrap();
    assert_eq!(all_drill.rows.len(), 2);
    assert_eq!(
        total_at(&all_drill, "gross_production"),
        &Cell::Number(145_000)
    );
    assert_eq!(
        total_at(&all_drill, "net_production"),
        &Cell::Number(118_000)
    );
    let audited_patients: Vec<String> = {
        let mut stmt = books
            .db
            .conn()
            .prepare(
                "SELECT DISTINCT patient_id FROM audit_event \
                 WHERE action = ?1 AND target_table = 'patient' AND patient_id IS NOT NULL \
                 ORDER BY patient_id",
            )
            .unwrap();
        stmt.query_map([REPORT_NAME], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let mut expected_patients = vec![books.patient_id.clone(), p2_id.clone()];
    expected_patients.sort();
    assert_eq!(audited_patients, expected_patients);

    // CSV export without PhiExport omits Patient column; with PhiExport includes it.
    limited_reader(&books, NO_PHI_EXPORT, Permission::ReportProduction, None);
    let no_phi_csv = catalog::export_report(
        &books.db,
        &Reader {
            user_id: NO_PHI_EXPORT,
        },
        REPORT_NAME,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..base.clone()
        },
    )
    .unwrap();
    assert!(!no_phi_csv.phi);
    assert!(!no_phi_csv.columns.iter().any(|c| c == "Patient"));
    insert_user(&books.db, WITH_PHI_EXPORT, "Phi Exporter");
    create_role(
        &books.db,
        WITH_PHI_EXPORT,
        "Phi Exporter",
        &[Permission::ReportProduction, Permission::PhiExport],
    );
    assign_role(&books.db, WITH_PHI_EXPORT, WITH_PHI_EXPORT, None);
    let with_phi_csv = catalog::export_report(
        &books.db,
        &Reader {
            user_id: WITH_PHI_EXPORT,
        },
        REPORT_NAME,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..base.clone()
        },
    )
    .unwrap();
    assert!(with_phi_csv.phi);
    assert!(with_phi_csv.columns.iter().any(|c| c == "Patient"));

    // Invalid group_by, provider_id, and drill tokens are cleanly rejected.
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("bogus".to_string()),
                ..base.clone()
            }
        ),
        Err(ReportError::Invalid("group_by"))
    ));
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                provider_id: Some("   ".to_string()),
                ..base.clone()
            }
        ),
        Err(ReportError::Invalid("provider_id"))
    ));
    for bad_drill in [
        "bogus",
        "provider:",
        "provider:nonexistent-id",
        "provider:a:b",
        "role:surgeon",
        "month:2026-13",
        "month:2026-1",
        "office_provider:onlyone",
        "office_provider::grace",
        "office_provider:north:nonexistent-id",
        "office_provider:a:b:c",
    ] {
        assert!(
            matches!(
                run(
                    &books,
                    &READER,
                    &ReportRequest {
                        drill: Some(bad_drill.to_string()),
                        ..base.clone()
                    }
                ),
                Err(ReportError::Invalid("drill"))
            ),
            "expected Invalid(drill) for {bad_drill:?}"
        );
    }
    assert!(
        all_drill.columns.iter().any(|c| c.key == "gross_production"
            && c.kind == ColumnKind::Money
            && c.basis.is_some())
    );
}

#[test]
fn rescheduled_appointment_and_procedure_first_attribution() {
    let mut books = books();
    set_provider_role(&books.db, GRACE, "Dr. Grace", "dentist");
    insert_provider_with_role(&books.db, RAO, "Dr. Rao", "dentist");
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, CHAIR_1, NORTH);
    insert_prakari_provider_office(&books.db, GRACE, NORTH, "2026-01-01", None);
    insert_prakari_provider_office(&books.db, RAO, NORTH, "2026-01-01", None);
    add_hours(&books, NORTH, CHAIR_1, None, 4, "08:00", "17:00");
    add_hours(&books, NORTH, CHAIR_1, Some(GRACE), 4, "08:00", "17:00");

    at_noon(&mut books, "2026-10-08");
    // Book 09:00-11:00 (120m) for Grace, then reschedule to 14:00-14:30 (30m), then complete.
    // Released 09:00-11:00 reservation must NOT inflate occupied hours!
    let appt_id = schedule::book_appointment(
        &books.db,
        &request("rs-book", "rs-book"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: NORTH,
            visit: LocalRange {
                starts_local: Some("2026-10-08T09:00:00"),
                ends_local: Some("2026-10-08T11:00:00"),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_1,
                range: LocalRange {
                    starts_local: Some("2026-10-08T09:00:00"),
                    ends_local: Some("2026-10-08T11:00:00"),
                    start_utc_offset: None,
                    end_utc_offset: None,
                },
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: LocalRange {
                    starts_local: Some("2026-10-08T09:00:00"),
                    ends_local: Some("2026-10-08T11:00:00"),
                    start_utc_offset: None,
                    end_utc_offset: None,
                },
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    let moved_range = LocalRange {
        starts_local: Some("2026-10-08T14:00:00"),
        ends_local: Some("2026-10-08T14:30:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::reschedule_appointment(
        &books.db,
        &request("rs-move", "rs-move"),
        &appt_id,
        &schedule::Placement {
            visit: moved_range,
            operatory: Some(ResourceSegment {
                resource_id: CHAIR_1,
                range: moved_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: GRACE,
                range: moved_range,
            }),
            hygienist: None,
        },
    )
    .unwrap();
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appt_id],
    );

    // Post a $500 procedure for Grace at North, then post a $100 discount line whose
    // journal_line columns say South / Dr. Rao; procedure-first attribution must keep
    // the $100 discount on North / Dr. Grace (net $400).
    let proc_id = post_procedure_charge(
        &books,
        &ChargeSpec {
            key: "rs-proc",
            chart_id: &books.chart_id,
            provider_id: GRACE,
            office_id: NORTH,
            on: "2026-10-08",
            fee_cents: 50_000,
            appointment_id: Some(&appt_id),
        },
    );
    let adj_cmd = "01JA00000000000000000007A1";
    execute(
        &books.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_patient_adjustment', ?1, 'hash', '', '2026-10-08T16:00:00.000Z')",
        [adj_cmd, PRAKARI_ACTOR],
    );
    let acct = |role: &str| -> String {
        books
            .db
            .conn()
            .query_row(
                "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
                [PRAKARI_PRACTICE, role],
                |r| r.get(0),
            )
            .unwrap()
    };
    let disc_acct = acct("discount");
    let ar_acct = acct("accounts_receivable");
    let mut disc_line = NewLine::debit(&disc_acct, SOUTH, 10_000);
    disc_line.procedure_id = Some(&proc_id);
    disc_line.provider_id = Some(RAO);
    disc_line.chart_id = Some(&books.chart_id);
    let mut ar_line = NewLine::credit(&ar_acct, SOUTH, 10_000);
    ar_line.procedure_id = Some(&proc_id);
    ar_line.provider_id = Some(RAO);
    ar_line.chart_id = Some(&books.chart_id);
    ar_line.responsible_person_id = Some(&books.person_id);
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-10-08"),
            command_id: adj_cmd,
            lines: &[disc_line, ar_line],
        },
    )
    .unwrap();

    let report = run(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-10-08")),
            to: Some(date("2026-10-08")),
            group_by: Some("office_provider".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(report.rows.len(), 1);
    let row = row_by_key(&report, &format!("{NORTH}:{GRACE}"));
    assert_eq!(
        cell_at(&report, row, "occupied_hours"),
        &Cell::Text("0.50".to_string())
    );
    assert_eq!(cell_at(&report, row, "completed_visits"), &Cell::Number(1));
    assert_eq!(
        cell_at(&report, row, "gross_production"),
        &Cell::Number(50_000)
    );
    assert_eq!(
        cell_at(&report, row, "net_production"),
        &Cell::Number(40_000)
    );
    assert_eq!(
        cell_at(&report, row, "net_per_occupied_hour"),
        &Cell::Number(80_000)
    );
}
