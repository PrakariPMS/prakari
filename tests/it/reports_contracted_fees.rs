use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::db::{Clock, Db};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    Cell, Column, ColumnKind, Definition, Report, ReportError, ReportRequest, Row,
};

const REPORT_NAME: &str = "contracted_fees";
const CROWN_CODE_ID: &str = "01JA0000000000000000000601";
const BUILDUP_CODE_ID: &str = "01JA0000000000000000000602";
const ZERO_CODE_ID: &str = "01JA0000000000000000000603";
const NULL_PRACTICE_CODE_ID: &str = "01JA0000000000000000000604";
const NO_CONTRACT_CODE_ID: &str = "01JA0000000000000000000605";
const NULL_CONTRACT_CODE_ID: &str = "01JA0000000000000000000606";
const NO_PRACTICE_CODE_ID: &str = "01JA0000000000000000000607";
const FUTURE_CODE_ID: &str = "01JA0000000000000000000608";
const OFFICE_ONLY_CODE_ID: &str = "01JA0000000000000000000609";
const LOWERED_CODE_ID: &str = "01JA0000000000000000000610";
const SECOND_CROWN_CODE_ID: &str = "01JA0000000000000000000611";

const DELTA_CARRIER: &str = "01JA0000000000000000000621";
const METLIFE_CARRIER: &str = "01JA0000000000000000000622";
const GUARDIAN_CARRIER: &str = "01JA0000000000000000000623";
const AETNA_CARRIER: &str = "01JA0000000000000000000624";
const ALPHA_CARRIER: &str = "01JA0000000000000000000625";
const BETA_CARRIER: &str = "01JA0000000000000000000626";

const DELTA_PLAN: &str = "01JA0000000000000000000631";
const METLIFE_PLAN: &str = "01JA0000000000000000000632";
const GUARDIAN_PLAN: &str = "01JA0000000000000000000633";
const AETNA_PLAN: &str = "01JA0000000000000000000634";
const UNLISTED_NO_SCHEDULE_PLAN: &str = "01JA0000000000000000000635";
const HIDDEN_SCHEDULE_PLAN: &str = "01JA0000000000000000000636";
const ALPHA_PLAN_A: &str = "01JA0000000000000000000637";
const ALPHA_PLAN_Z: &str = "01JA0000000000000000000638";
const BETA_PLAN_A: &str = "01JA0000000000000000000639";

const DELTA_SCHEDULE: &str = "01JA0000000000000000000641";
const METLIFE_SCHEDULE: &str = "01JA0000000000000000000642";
const GUARDIAN_SCHEDULE: &str = "01JA0000000000000000000643";
const AETNA_SCHEDULE: &str = "01JA0000000000000000000644";
const HIDDEN_SCHEDULE: &str = "01JA0000000000000000000645";
const TIE_SCHEDULE: &str = "01JA0000000000000000000646";

const PRODUCTION_ONLY_USER: &str = "01JA0000000000000000000651";
const CHICAGO_FINANCIAL_USER: &str = "01JA0000000000000000000652";

const INITIAL_DATE: &str = "2020-01-01";
const RAISE_DATE: &str = "2026-11-04";
const NEXT_MONTH_DATE: &str = "2026-12-01";
const FUTURE_DATE: &str = "2027-01-01";

const CROWN_BEFORE: i64 = 145_000;
const CROWN_AFTER: i64 = 152_500;
const DELTA_CROWN: i64 = 118_000;
const METLIFE_CROWN: i64 = 110_000;
const GUARDIAN_CROWN: i64 = 125_000;
const BUILDUP_PRACTICE: i64 = 28_500;
const AETNA_BUILDUP: i64 = 15_000;

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap(),
    )
}

fn insert_schedule(db: &Db, id: &str, name: &str, is_hidden: i64) {
    execute(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name, is_hidden) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![id, PRAKARI_PRACTICE, name, is_hidden],
    );
}

fn insert_dated_fee(
    db: &Db,
    schedule: &str,
    code: &str,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    effective_from: &str,
    amount_cents: Option<i64>,
) {
    execute(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, office_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            schedule,
            code,
            office_id,
            provider_id,
            effective_from,
            amount_cents
        ],
    );
}

fn insert_carrier(db: &Db, id: &str, name: &str) {
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn insert_plan(
    db: &Db,
    id: &str,
    carrier_id: &str,
    name: &str,
    fee_schedule_id: Option<&str>,
    allowed_fee_schedule_id: Option<&str>,
) {
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, fee_schedule_id, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            id,
            PRAKARI_PRACTICE,
            carrier_id,
            name,
            fee_schedule_id,
            allowed_fee_schedule_id
        ],
    );
}

fn run(db: &Db, reader: &Reader) -> Result<Report, ReportError> {
    catalog::run_report(db, reader, REPORT_NAME, &ReportRequest::default())
}

fn run_ok(db: &Db) -> Report {
    run(db, &READER).unwrap()
}

fn three_ppo_books() -> Books {
    let books = books();
    insert_code(&books.db, CROWN_CODE_ID, "D2740");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        Some(CROWN_BEFORE),
    );

    for (schedule_id, schedule_name, carrier_id, carrier_name, plan_id, plan_name, contracted) in [
        (
            DELTA_SCHEDULE,
            "Delta allowed",
            DELTA_CARRIER,
            "Delta",
            DELTA_PLAN,
            "PPO",
            DELTA_CROWN,
        ),
        (
            METLIFE_SCHEDULE,
            "MetLife allowed",
            METLIFE_CARRIER,
            "MetLife",
            METLIFE_PLAN,
            "PDP Plus",
            METLIFE_CROWN,
        ),
        (
            GUARDIAN_SCHEDULE,
            "Guardian allowed",
            GUARDIAN_CARRIER,
            "Guardian",
            GUARDIAN_PLAN,
            "DentalGuard",
            GUARDIAN_CROWN,
        ),
    ] {
        insert_schedule(&books.db, schedule_id, schedule_name, 0);
        insert_fee(&books.db, schedule_id, CROWN_CODE_ID, Some(contracted));
        insert_carrier(&books.db, carrier_id, carrier_name);
        insert_plan(
            &books.db,
            plan_id,
            carrier_id,
            plan_name,
            None,
            Some(schedule_id),
        );
    }

    books
}

fn expected_columns() -> Vec<Column> {
    vec![
        Column {
            key: "carrier".to_string(),
            label: "Carrier".to_string(),
            kind: ColumnKind::Text,
            basis: None,
            phi: false,
        },
        Column {
            key: "plan".to_string(),
            label: "Plan".to_string(),
            kind: ColumnKind::Text,
            basis: None,
            phi: false,
        },
        Column {
            key: "code".to_string(),
            label: "Code".to_string(),
            kind: ColumnKind::Text,
            basis: None,
            phi: false,
        },
        Column {
            key: "practice".to_string(),
            label: "Practice fee".to_string(),
            kind: ColumnKind::Money,
            basis: Some("the practice schedule today".to_string()),
            phi: false,
        },
        Column {
            key: "contracted".to_string(),
            label: "Contracted fee".to_string(),
            kind: ColumnKind::Money,
            basis: Some("the plan's allowed schedule today".to_string()),
            phi: false,
        },
        Column {
            key: "share".to_string(),
            label: "Share".to_string(),
            kind: ColumnKind::Percent,
            basis: None,
            phi: false,
        },
        Column {
            key: "previous".to_string(),
            label: "Share before".to_string(),
            kind: ColumnKind::Percent,
            basis: None,
            phi: false,
        },
        Column {
            key: "since".to_string(),
            label: "Practice fee since".to_string(),
            kind: ColumnKind::Date,
            basis: None,
            phi: false,
        },
    ]
}

struct ExpectedRow<'a> {
    plan_id: &'a str,
    code_id: &'a str,
    carrier: &'a str,
    plan: &'a str,
    code: &'a str,
    practice: i64,
    contracted: i64,
    share: i64,
    previous: Option<i64>,
    since: &'a str,
}

fn row_of(expected: ExpectedRow<'_>) -> Row {
    Row {
        key: format!("{}:{}", expected.plan_id, expected.code_id),
        cells: vec![
            Cell::Text(expected.carrier.to_string()),
            Cell::Text(expected.plan.to_string()),
            Cell::Text(expected.code.to_string()),
            Cell::Number(expected.practice),
            Cell::Number(expected.contracted),
            Cell::Number(expected.share),
            expected.previous.map_or(Cell::Empty, Cell::Number),
            Cell::Text(expected.since.to_string()),
        ],
        drill: None,
        patient_id: None,
    }
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office_id: Option<&str>) {
    execute(
        &books.db,
        "INSERT INTO user (id, name) VALUES (?1, ?2)",
        [user_id, user_id],
    );
    execute(
        &books.db,
        "INSERT INTO role (id, name) VALUES (?1, ?2)",
        [user_id, user_id],
    );
    execute(
        &books.db,
        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
        [user_id, permission.as_str()],
    );
    execute(
        &books.db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![user_id, user_id, user_id, office_id, ROLE_EFFECTIVE_FROM],
    );
}

#[derive(Debug, PartialEq, Eq)]
struct StoredFee {
    schedule_id: String,
    code_id: String,
    office_id: Option<String>,
    provider_id: Option<String>,
    effective_from: String,
    amount_cents: Option<i64>,
}

fn fee_rows_for_schedules(db: &Db, schedules: &[&str]) -> Vec<StoredFee> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT fee_schedule_id, procedure_code_id, office_id, provider_id, effective_from, amount_cents \
             FROM fee \
             WHERE fee_schedule_id IN (?1, ?2, ?3) \
             ORDER BY fee_schedule_id, procedure_code_id, effective_from, id",
        )
        .unwrap();
    statement
        .query_map([schedules[0], schedules[1], schedules[2]], |row| {
            Ok(StoredFee {
                schedule_id: row.get(0)?,
                code_id: row.get(1)?,
                office_id: row.get(2)?,
                provider_id: row.get(3)?,
                effective_from: row.get(4)?,
                amount_cents: row.get(5)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn audit_rows(db: &Db) -> Vec<(String, Option<String>, String)> {
    let mut statement = db
        .conn()
        .prepare("SELECT action, permission, outcome FROM audit_event ORDER BY position")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_practice_fee_raised_from_1450_to_1525_lowers_three_shares_and_shows_the_share_before() {
    let mut books = three_ppo_books();
    insert_code(&books.db, BUILDUP_CODE_ID, "D2950");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE_ID,
        Some(BUILDUP_PRACTICE),
    );
    insert_schedule(&books.db, AETNA_SCHEDULE, "Aetna allowed", 0);
    insert_fee(
        &books.db,
        AETNA_SCHEDULE,
        BUILDUP_CODE_ID,
        Some(AETNA_BUILDUP),
    );
    insert_carrier(&books.db, AETNA_CARRIER, "Aetna");
    insert_plan(
        &books.db,
        AETNA_PLAN,
        AETNA_CARRIER,
        "PPO",
        None,
        Some(AETNA_SCHEDULE),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        RAISE_DATE,
        Some(CROWN_AFTER),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        FUTURE_DATE,
        Some(160_000),
    );

    let before = run_ok(&books.db);
    assert_eq!(before.name, REPORT_NAME);
    assert_eq!(before.title, "Contracted fees");
    assert_eq!(before.period, None);
    assert_eq!(before.office_id, None);
    assert_eq!(before.filters, Vec::new());
    assert_eq!(before.totals, None);
    assert_eq!(before.totals_drill, None);
    assert!(!before.drilled);
    assert_eq!(before.columns, expected_columns());
    assert_eq!(
        before.definitions,
        vec![
            Definition {
                term: "Practice fee".to_string(),
                text: "The fee in force today on the practice default fee schedule (latest effective date on or before practice today). Fees scoped to an office or provider are not compared.".to_string(),
            },
            Definition {
                term: "Contracted fee".to_string(),
                text: "The fee in force today on each plan's allowed fee schedule, excluding hidden schedules and fees scoped to an office or provider.".to_string(),
            },
            Definition {
                term: "Share".to_string(),
                text: "Contracted fee divided by the practice fee, in percent rounded half up.".to_string(),
            },
            Definition {
                term: "Share before".to_string(),
                text: "Contracted fee divided by the previous practice fee before the current one took effect. A share below the share before means the practice fee rose and this contract now pays a smaller part of it.".to_string(),
            },
        ]
    );
    assert_eq!(
        before.rows,
        vec![
            row_of(ExpectedRow {
                plan_id: AETNA_PLAN,
                code_id: BUILDUP_CODE_ID,
                carrier: "Aetna",
                plan: "PPO",
                code: "D2950",
                practice: BUILDUP_PRACTICE,
                contracted: AETNA_BUILDUP,
                share: 5_263,
                previous: None,
                since: INITIAL_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: METLIFE_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "MetLife",
                plan: "PDP Plus",
                code: "D2740",
                practice: CROWN_BEFORE,
                contracted: METLIFE_CROWN,
                share: 7_586,
                previous: None,
                since: INITIAL_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: DELTA_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "Delta",
                plan: "PPO",
                code: "D2740",
                practice: CROWN_BEFORE,
                contracted: DELTA_CROWN,
                share: 8_138,
                previous: None,
                since: INITIAL_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: GUARDIAN_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "Guardian",
                plan: "DentalGuard",
                code: "D2740",
                practice: CROWN_BEFORE,
                contracted: GUARDIAN_CROWN,
                share: 8_621,
                previous: None,
                since: INITIAL_DATE,
            }),
        ]
    );

    books.db.set_clock(utc(2026, 11, 4, 18, 0, 0));
    let after = run_ok(&books.db);
    assert_eq!(
        after.rows,
        vec![
            row_of(ExpectedRow {
                plan_id: METLIFE_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "MetLife",
                plan: "PDP Plus",
                code: "D2740",
                practice: CROWN_AFTER,
                contracted: METLIFE_CROWN,
                share: 7_213,
                previous: Some(7_586),
                since: RAISE_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: DELTA_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "Delta",
                plan: "PPO",
                code: "D2740",
                practice: CROWN_AFTER,
                contracted: DELTA_CROWN,
                share: 7_738,
                previous: Some(8_138),
                since: RAISE_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: GUARDIAN_PLAN,
                code_id: CROWN_CODE_ID,
                carrier: "Guardian",
                plan: "DentalGuard",
                code: "D2740",
                practice: CROWN_AFTER,
                contracted: GUARDIAN_CROWN,
                share: 8_197,
                previous: Some(8_621),
                since: RAISE_DATE,
            }),
            row_of(ExpectedRow {
                plan_id: AETNA_PLAN,
                code_id: BUILDUP_CODE_ID,
                carrier: "Aetna",
                plan: "PPO",
                code: "D2950",
                practice: BUILDUP_PRACTICE,
                contracted: AETNA_BUILDUP,
                share: 5_263,
                previous: None,
                since: INITIAL_DATE,
            }),
        ]
    );

    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        NEXT_MONTH_DATE,
        Some(160_000),
    );
    books.db.set_clock(utc(2026, 12, 1, 18, 0, 0));
    let third = run_ok(&books.db);
    let delta_third = third
        .rows
        .iter()
        .find(|row| row.key == format!("{DELTA_PLAN}:{CROWN_CODE_ID}"))
        .unwrap();
    assert_eq!(delta_third.cells[3], Cell::Number(160_000));
    assert_eq!(delta_third.cells[5], Cell::Number(7_375));
    assert_eq!(delta_third.cells[6], Cell::Number(7_738));
    assert_eq!(
        delta_third.cells[7],
        Cell::Text(NEXT_MONTH_DATE.to_string())
    );
}

#[test]
fn the_contracted_fees_are_unchanged_by_the_practice_fee_change() {
    let mut books = three_ppo_books();
    let schedules = [DELTA_SCHEDULE, METLIFE_SCHEDULE, GUARDIAN_SCHEDULE];
    let snapshot_before = fee_rows_for_schedules(&books.db, &schedules);

    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        RAISE_DATE,
        Some(CROWN_AFTER),
    );
    books.db.set_clock(utc(2026, 11, 4, 18, 0, 0));

    let report = run_ok(&books.db);
    let contracted_by_carrier: Vec<(&str, i64)> = report
        .rows
        .iter()
        .map(|row| match (&row.cells[0], &row.cells[4]) {
            (Cell::Text(carrier), Cell::Number(contracted)) => (carrier.as_str(), *contracted),
            other => panic!("unexpected cells: {other:?}"),
        })
        .collect();
    assert_eq!(
        contracted_by_carrier,
        vec![
            ("MetLife", METLIFE_CROWN),
            ("Delta", DELTA_CROWN),
            ("Guardian", GUARDIAN_CROWN),
        ]
    );
    assert_eq!(
        fee_rows_for_schedules(&books.db, &schedules),
        snapshot_before
    );
}

#[test]
fn the_raise_takes_effect_on_the_practice_local_date() {
    let mut books = three_ppo_books();
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        RAISE_DATE,
        Some(CROWN_AFTER),
    );

    books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    let evening_before = run_ok(&books.db);
    let delta_evening = evening_before
        .rows
        .iter()
        .find(|row| row.key == format!("{DELTA_PLAN}:{CROWN_CODE_ID}"))
        .unwrap();
    assert_eq!(delta_evening.cells[3], Cell::Number(CROWN_BEFORE));
    assert_eq!(delta_evening.cells[5], Cell::Number(8_138));
    assert_eq!(delta_evening.cells[6], Cell::Empty);
    assert_eq!(delta_evening.cells[7], Cell::Text(INITIAL_DATE.to_string()));

    books.db.set_clock(utc(2026, 11, 4, 6, 59, 59));
    let one_second_before = run_ok(&books.db);
    let delta_second_before = one_second_before
        .rows
        .iter()
        .find(|row| row.key == format!("{DELTA_PLAN}:{CROWN_CODE_ID}"))
        .unwrap();
    assert_eq!(delta_second_before.cells[3], Cell::Number(CROWN_BEFORE));
    assert_eq!(delta_second_before.cells[5], Cell::Number(8_138));
    assert_eq!(delta_second_before.cells[6], Cell::Empty);

    books.db.set_clock(utc(2026, 11, 4, 7, 0, 0));
    let midnight_local = run_ok(&books.db);
    let delta_after = midnight_local
        .rows
        .iter()
        .find(|row| row.key == format!("{DELTA_PLAN}:{CROWN_CODE_ID}"))
        .unwrap();
    assert_eq!(delta_after.cells[3], Cell::Number(CROWN_AFTER));
    assert_eq!(delta_after.cells[5], Cell::Number(7_738));
    assert_eq!(delta_after.cells[6], Cell::Number(8_138));
    assert_eq!(delta_after.cells[7], Cell::Text(RAISE_DATE.to_string()));
}

#[test]
fn plans_whose_share_fell_sort_first_then_lowest_share() {
    let mut books = three_ppo_books();
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        None,
        None,
        RAISE_DATE,
        Some(CROWN_AFTER),
    );
    insert_code(&books.db, BUILDUP_CODE_ID, "D2950");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        BUILDUP_CODE_ID,
        Some(BUILDUP_PRACTICE),
    );
    insert_schedule(&books.db, AETNA_SCHEDULE, "Aetna allowed", 0);
    insert_fee(
        &books.db,
        AETNA_SCHEDULE,
        BUILDUP_CODE_ID,
        Some(AETNA_BUILDUP),
    );
    insert_carrier(&books.db, AETNA_CARRIER, "Aetna");
    insert_plan(
        &books.db,
        AETNA_PLAN,
        AETNA_CARRIER,
        "PPO",
        None,
        Some(AETNA_SCHEDULE),
    );

    insert_code(&books.db, LOWERED_CODE_ID, "D2750");
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        LOWERED_CODE_ID,
        None,
        None,
        INITIAL_DATE,
        Some(100_000),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        LOWERED_CODE_ID,
        None,
        None,
        RAISE_DATE,
        Some(80_000),
    );
    insert_fee(&books.db, AETNA_SCHEDULE, LOWERED_CODE_ID, Some(60_000));

    insert_code(&books.db, SECOND_CROWN_CODE_ID, "D2745");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        SECOND_CROWN_CODE_ID,
        Some(100_000),
    );
    insert_schedule(&books.db, TIE_SCHEDULE, "Tie allowed", 0);
    insert_fee(&books.db, TIE_SCHEDULE, SECOND_CROWN_CODE_ID, Some(75_000));
    insert_fee(&books.db, TIE_SCHEDULE, LOWERED_CODE_ID, Some(60_000));
    insert_carrier(&books.db, BETA_CARRIER, "Beta");
    insert_carrier(&books.db, ALPHA_CARRIER, "Alpha");
    insert_plan(
        &books.db,
        BETA_PLAN_A,
        BETA_CARRIER,
        "Plan A",
        None,
        Some(TIE_SCHEDULE),
    );
    insert_plan(
        &books.db,
        ALPHA_PLAN_Z,
        ALPHA_CARRIER,
        "Plan Z",
        None,
        Some(TIE_SCHEDULE),
    );
    insert_plan(
        &books.db,
        ALPHA_PLAN_A,
        ALPHA_CARRIER,
        "Plan A",
        None,
        Some(TIE_SCHEDULE),
    );

    books.db.set_clock(utc(2026, 11, 4, 18, 0, 0));
    let report = run_ok(&books.db);
    let ordered: Vec<(&str, &str, &str, i64, Option<i64>)> = report
        .rows
        .iter()
        .map(|row| {
            match (
                &row.cells[0],
                &row.cells[1],
                &row.cells[2],
                &row.cells[5],
                &row.cells[6],
            ) {
                (
                    Cell::Text(carrier),
                    Cell::Text(plan),
                    Cell::Text(code),
                    Cell::Number(share),
                    Cell::Number(previous),
                ) => (
                    carrier.as_str(),
                    plan.as_str(),
                    code.as_str(),
                    *share,
                    Some(*previous),
                ),
                (
                    Cell::Text(carrier),
                    Cell::Text(plan),
                    Cell::Text(code),
                    Cell::Number(share),
                    Cell::Empty,
                ) => (carrier.as_str(), plan.as_str(), code.as_str(), *share, None),
                other => panic!("unexpected cells: {other:?}"),
            }
        })
        .collect();
    assert_eq!(
        ordered,
        vec![
            ("MetLife", "PDP Plus", "D2740", 7_213, Some(7_586)),
            ("Delta", "PPO", "D2740", 7_738, Some(8_138)),
            ("Guardian", "DentalGuard", "D2740", 8_197, Some(8_621)),
            ("Aetna", "PPO", "D2950", 5_263, None),
            ("Aetna", "PPO", "D2750", 7_500, Some(6_000)),
            ("Alpha", "Plan A", "D2745", 7_500, None),
            ("Alpha", "Plan A", "D2750", 7_500, Some(6_000)),
            ("Alpha", "Plan Z", "D2745", 7_500, None),
            ("Alpha", "Plan Z", "D2750", 7_500, Some(6_000)),
            ("Beta", "Plan A", "D2745", 7_500, None),
            ("Beta", "Plan A", "D2750", 7_500, Some(6_000)),
        ]
    );
}

#[test]
fn plans_without_an_allowed_schedule_hidden_schedules_and_codes_without_both_fees_are_not_listed() {
    let books = books();
    insert_code(&books.db, CROWN_CODE_ID, "D2740");
    insert_code(&books.db, ZERO_CODE_ID, "D0190");
    insert_code(&books.db, NULL_PRACTICE_CODE_ID, "D0191");
    insert_code(&books.db, NO_CONTRACT_CODE_ID, "D0192");
    insert_code(&books.db, NULL_CONTRACT_CODE_ID, "D0193");
    insert_code(&books.db, NO_PRACTICE_CODE_ID, "D0194");
    insert_code(&books.db, FUTURE_CODE_ID, "D0195");

    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        Some(CROWN_BEFORE),
    );
    insert_fee(&books.db, PRACTICE_SCHEDULE, ZERO_CODE_ID, Some(0));
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        NULL_PRACTICE_CODE_ID,
        None,
        None,
        INITIAL_DATE,
        Some(100_000),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        NULL_PRACTICE_CODE_ID,
        None,
        None,
        "2026-01-01",
        None,
    );
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        NO_CONTRACT_CODE_ID,
        Some(50_000),
    );
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        NULL_CONTRACT_CODE_ID,
        Some(50_000),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        FUTURE_CODE_ID,
        None,
        None,
        FUTURE_DATE,
        Some(80_000),
    );

    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta allowed", 0);
    insert_fee(&books.db, DELTA_SCHEDULE, CROWN_CODE_ID, Some(DELTA_CROWN));
    insert_fee(&books.db, DELTA_SCHEDULE, ZERO_CODE_ID, Some(10_000));
    insert_fee(
        &books.db,
        DELTA_SCHEDULE,
        NULL_PRACTICE_CODE_ID,
        Some(10_000),
    );
    insert_dated_fee(
        &books.db,
        DELTA_SCHEDULE,
        NULL_CONTRACT_CODE_ID,
        None,
        None,
        INITIAL_DATE,
        Some(40_000),
    );
    insert_dated_fee(
        &books.db,
        DELTA_SCHEDULE,
        NULL_CONTRACT_CODE_ID,
        None,
        None,
        "2026-01-01",
        None,
    );
    insert_fee(&books.db, DELTA_SCHEDULE, NO_PRACTICE_CODE_ID, Some(40_000));
    insert_fee(&books.db, DELTA_SCHEDULE, FUTURE_CODE_ID, Some(60_000));

    insert_schedule(&books.db, HIDDEN_SCHEDULE, "Hidden allowed", 1);
    insert_fee(&books.db, HIDDEN_SCHEDULE, CROWN_CODE_ID, Some(90_000));

    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        None,
        Some(DELTA_SCHEDULE),
    );
    insert_plan(
        &books.db,
        UNLISTED_NO_SCHEDULE_PLAN,
        DELTA_CARRIER,
        "No allowed",
        Some(DELTA_SCHEDULE),
        None,
    );
    insert_plan(
        &books.db,
        HIDDEN_SCHEDULE_PLAN,
        DELTA_CARRIER,
        "Hidden",
        None,
        Some(HIDDEN_SCHEDULE),
    );

    let report = run_ok(&books.db);
    assert_eq!(
        report.rows,
        vec![row_of(ExpectedRow {
            plan_id: DELTA_PLAN,
            code_id: CROWN_CODE_ID,
            carrier: "Delta",
            plan: "PPO",
            code: "D2740",
            practice: CROWN_BEFORE,
            contracted: DELTA_CROWN,
            share: 8_138,
            previous: None,
            since: INITIAL_DATE,
        })]
    );
}

#[test]
fn an_office_scoped_practice_fee_is_not_compared() {
    let books = books();
    insert_code(&books.db, CROWN_CODE_ID, "D2740");
    insert_code(&books.db, OFFICE_ONLY_CODE_ID, "D2999");

    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        Some(CROWN_BEFORE),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        Some(PRAKARI_OFFICE),
        None,
        "2026-01-01",
        Some(200_000),
    );
    insert_scoped_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        CROWN_CODE_ID,
        Some(PRAKARI_PROVIDER),
        Some(210_000),
    );
    insert_dated_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        OFFICE_ONLY_CODE_ID,
        Some(PRAKARI_OFFICE),
        None,
        INITIAL_DATE,
        Some(90_000),
    );

    insert_schedule(&books.db, DELTA_SCHEDULE, "Delta allowed", 0);
    insert_fee(&books.db, DELTA_SCHEDULE, CROWN_CODE_ID, Some(DELTA_CROWN));
    insert_dated_fee(
        &books.db,
        DELTA_SCHEDULE,
        CROWN_CODE_ID,
        Some(PRAKARI_OFFICE),
        None,
        "2026-01-01",
        Some(90_000),
    );
    insert_scoped_fee(
        &books.db,
        DELTA_SCHEDULE,
        CROWN_CODE_ID,
        Some(PRAKARI_PROVIDER),
        Some(80_000),
    );
    insert_fee(&books.db, DELTA_SCHEDULE, OFFICE_ONLY_CODE_ID, Some(70_000));

    insert_carrier(&books.db, DELTA_CARRIER, "Delta");
    insert_plan(
        &books.db,
        DELTA_PLAN,
        DELTA_CARRIER,
        "PPO",
        None,
        Some(DELTA_SCHEDULE),
    );

    let report = run_ok(&books.db);
    assert_eq!(
        report.rows,
        vec![row_of(ExpectedRow {
            plan_id: DELTA_PLAN,
            code_id: CROWN_CODE_ID,
            carrier: "Delta",
            plan: "PPO",
            code: "D2740",
            practice: CROWN_BEFORE,
            contracted: DELTA_CROWN,
            share: 8_138,
            previous: None,
            since: INITIAL_DATE,
        })]
    );
}

#[test]
fn the_report_is_hidden_without_report_financial() {
    let books = three_ppo_books();
    insert_prakari_chicago_office(&books.db);
    limited_reader(
        &books,
        PRODUCTION_ONLY_USER,
        Permission::ReportProduction,
        None,
    );
    limited_reader(
        &books,
        CHICAGO_FINANCIAL_USER,
        Permission::ReportFinancial,
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    let production_only = Reader {
        user_id: PRODUCTION_ONLY_USER,
    };
    let chicago_financial = Reader {
        user_id: CHICAGO_FINANCIAL_USER,
    };

    let production_index: Vec<&str> = catalog::index(&books.db, &production_only)
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert!(!production_index.contains(&REPORT_NAME));

    let financial_index: Vec<&str> = catalog::index(&books.db, &chicago_financial)
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert!(financial_index.contains(&REPORT_NAME));

    let before_denied = audit_rows(&books.db);
    assert!(matches!(
        run(&books.db, &production_only),
        Err(ReportError::NotFound)
    ));
    let after_denied = audit_rows(&books.db);
    assert_eq!(after_denied.len(), before_denied.len() + 1);
    assert_eq!(
        after_denied.last().unwrap(),
        &(
            REPORT_NAME.to_string(),
            Some("report.financial".to_string()),
            "denied".to_string()
        )
    );

    let seen = run(&books.db, &chicago_financial).unwrap();
    assert_eq!(seen.rows.len(), 3);
    let after_seen = audit_rows(&books.db);
    assert_eq!(after_seen.len(), after_denied.len() + 1);
    assert_eq!(
        after_seen.last().unwrap(),
        &(REPORT_NAME.to_string(), None, "success".to_string())
    );
}
