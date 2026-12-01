use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time;
use prakari::permissions::Permission;
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportError, ReportRequest, Row,
};

const AGED_ON: &str = "2026-03-02";
const DAY_PAST: &str = "2026-06-16";
const LAST_DAY: &str = "2026-06-17";
const FORTY_FIVE_ON: &str = "2026-08-01";
const SAME_LEFT_ON: &str = "2026-05-03";
const OLDEST_ON: &str = "2026-01-15";
const TODAY: &str = "2026-09-15";
const UTC_DAY: &str = "2026-09-16";
const AGED_FEE: i64 = 18_750;
const YOUNG_FEE: i64 = 4_321;
const LAST_FEE: i64 = 9_100;
const TIE_EARLY_FEE: i64 = 9_000;
const TIE_LATE_FEE: i64 = 9_001;
const WIDE_FEE: i64 = 18_000;
const NARROW_FEE: i64 = 9_000;
const OPEN_FEE: i64 = 1_000;
const CLOSED_FEE: i64 = 4_444;
const DRAFT_FEE: i64 = 3_333;
const SOUTH_FEE: i64 = 4_321;
const LIMIT: i64 = 90;
const WIDE_LIMIT: i64 = 180;
const EXPIRED_LIMIT: i64 = 30;
const SECONDARY_LIMIT: i64 = 365;
const OVERRIDE_REASON: &str = "Payer portal was down until Friday";
const LISTED: &str = "A completed procedure with a fee above zero, on a chart with coverage in effect on the service date, the primary when several are, and on no claim that was submitted and not discarded, so a draft claim leaves it listed.";
const DAYS_OLD: &str = "Days from the service date to today at the procedure's office, the same count the filing-limit warning uses.";
const DAYS_LEFT: &str = "The plan's filing limit less days old. Zero is the last day; below zero the claim needs an override with a reason to submit";
const DELTA: &str = "01JA0000000000000000000C10";
const PPO: &str = "01JA0000000000000000000C11";
const AETNA: &str = "01JA0000000000000000000C12";
const HMO: &str = "01JA0000000000000000000C13";
const CIGNA: &str = "01JA0000000000000000000C14";
const DHMO: &str = "01JA0000000000000000000C15";
const EXPIRED_CARRIER: &str = "01JA0000000000000000000C16";
const EXPIRED_PLAN: &str = "01JA0000000000000000000C17";
const WIDE_CARRIER: &str = "01JA0000000000000000000C18";
const WIDE_PLAN: &str = "01JA0000000000000000000C19";
const OPEN_CARRIER: &str = "01JA0000000000000000000C1A";
const OPEN_PLAN: &str = "01JA0000000000000000000C1B";
const ZERO_CODE: &str = "01JA0000000000000000000C1C";
const NULL_CODE: &str = "01JA0000000000000000000C1D";
const NORTH_ONLY: &str = "01JA0000000000000000000C90";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000C91";
const CLAIM_VIEW_ONLY: &str = "01JA0000000000000000000C92";

struct Person {
    patient_id: String,
    person_id: String,
    chart_id: String,
}

fn september_fifteenth() -> Books {
    at_utc(4, 0)
}

fn offices_split_the_day() -> Books {
    at_utc(5, 30)
}

fn at_utc(hour: u32, minute: u32) -> Books {
    let mut books = books();
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 9, 16, hour, minute, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
    books
}

fn person(books: &Books, key: &str, first: &str, last: &str) -> Person {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    Person {
        patient_id,
        person_id,
        chart_id,
    }
}

fn carrier(books: &Books, id: &str, name: &str) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn plan(books: &Books, id: &str, carrier_id: &str, name: &str, limit: Option<i64>) {
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, filing_limit_days) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, PRAKARI_PRACTICE, carrier_id, name, limit],
    );
}

fn cover(
    books: &Books,
    id: &str,
    person: &Person,
    plan_id: &str,
    ordinal: &str,
    from: &str,
    to: Option<&str>,
) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
          effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![
            id,
            person.chart_id,
            plan_id,
            person.person_id,
            ordinal,
            from,
            to
        ],
    );
}

fn delta(books: &Books, limit: Option<i64>) {
    carrier(books, DELTA, "Delta");
    plan(books, PPO, DELTA, "PPO", limit);
}

fn complete_at(
    books: &Books,
    key: &str,
    chart_id: &str,
    code: &str,
    on: &str,
    office_id: &str,
    fee: Option<i64>,
) -> String {
    if let Some(cents) = fee
        && code == CODE
    {
        set_practice_fee(&books.db, cents);
    }
    clinical::complete_procedure(
        &books.db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code,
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
    .unwrap()
    .procedure_id
}

fn worklist(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "aged_unbilled", request).unwrap()
}

fn listed(books: &Books) -> Report {
    worklist(books, &READER, &ReportRequest::default())
}

fn office_request(office_id: &str) -> ReportRequest {
    ReportRequest {
        office_id: Some(office_id.to_string()),
        ..ReportRequest::default()
    }
}

fn names_of(books: &Books, reader: &Reader) -> Vec<String> {
    catalog::index(&books.db, reader)
        .unwrap()
        .into_iter()
        .map(|definition| definition.name.to_string())
        .collect()
}

fn limited(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn reader(user_id: &'static str) -> Reader<'static> {
    Reader { user_id }
}

fn claim_for(
    books: &Books,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedure_id: &str,
) -> String {
    claims::create_claim(
        &books.db,
        &request(key, "hash"),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap()
}

fn submit_with_override(books: &Books, key: &str, claim_id: &str) {
    claims::submit_claim_paper_with_override(
        &books.db,
        &request(key, "hash"),
        claim_id,
        Some(OVERRIDE_REASON),
    )
    .unwrap();
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn figure(fee: i64, days_old: i64, limit: Option<i64>, days_left: Option<i64>) -> [Cell; 4] {
    [
        Cell::Number(fee),
        Cell::Number(days_old),
        limit.map_or(Cell::Empty, Cell::Number),
        days_left.map_or(Cell::Empty, Cell::Number),
    ]
}

fn cells(
    patient: &str,
    service: &str,
    code: &str,
    carrier: &str,
    plan: &str,
    figures: [Cell; 4],
) -> Vec<Cell> {
    vec![
        Cell::Text(patient.to_string()),
        Cell::Text(service.to_string()),
        Cell::Text(code.to_string()),
        figures[0].clone(),
        Cell::Text(carrier.to_string()),
        Cell::Text(plan.to_string()),
        figures[1].clone(),
        figures[2].clone(),
        figures[3].clone(),
    ]
}

fn fee_total(cents: i64) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(cents),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
    ]
}

fn assert_row(row: &Row, key: &str, patient_id: &str, cells: Vec<Cell>) {
    assert_eq!(row.key, key);
    assert_eq!(row.patient_id.as_deref(), Some(patient_id));
    assert_eq!(row.drill, None);
    assert_eq!(row.cells, cells);
}

fn keys(report: &Report) -> Vec<&str> {
    report.rows.iter().map(|row| row.key.as_str()).collect()
}

fn claim_lines(books: &Books, procedure_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM claim_line WHERE procedure_id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn claim_column(books: &Books, claim_id: &str, column: &str) -> Option<String> {
    books
        .db
        .conn()
        .query_row(
            &format!("SELECT {column} FROM claim WHERE id = ?1"),
            [claim_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn local_day(books: &Books, office_id: &str) -> NaiveDate {
    local_time::local_today(&books.db, office_id).unwrap()
}

fn aged_audits(books: &Books) -> Vec<(String, Option<String>, String)> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT action, permission, outcome FROM audit_event \
             WHERE action = 'aged_unbilled' ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

#[test]
fn a_procedure_197_days_old_under_a_90_day_limit_is_first_with_days_left_minus_107() {
    let books = september_fifteenth();
    assert_eq!(books.db.now_utc().date(), date(UTC_DAY));
    assert_eq!(local_day(&books, PRAKARI_OFFICE), date(TODAY));
    delta(&books, Some(LIMIT));
    carrier(&books, AETNA, "Aetna");
    plan(&books, HMO, AETNA, "HMO", Some(SECONDARY_LIMIT));
    carrier(&books, EXPIRED_CARRIER, "Old");
    plan(
        &books,
        EXPIRED_PLAN,
        EXPIRED_CARRIER,
        "Gone",
        Some(EXPIRED_LIMIT),
    );
    carrier(&books, CIGNA, "Cigna");
    plan(&books, DHMO, CIGNA, "DHMO", Some(LIMIT));
    let moss = person(&books, "moss", "Lina", "Moss");
    cover(
        &books,
        "01JA0000000000000000000C20",
        &moss,
        EXPIRED_PLAN,
        "primary",
        "2019-01-01",
        Some("2019-06-01"),
    );
    cover(
        &books,
        "01JA0000000000000000000C21",
        &moss,
        HMO,
        "secondary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C22",
        &moss,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    let chen = person(&books, "chen", "Wei", "Chen");
    cover(
        &books,
        "01JA0000000000000000000C23",
        &chen,
        DHMO,
        "secondary",
        "2020-01-01",
        None,
    );
    let aged = complete_at(
        &books,
        "aged",
        &moss.chart_id,
        CODE,
        AGED_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let young = complete_at(
        &books,
        "young",
        &chen.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(YOUNG_FEE),
    );
    let definition = REPORTS
        .iter()
        .find(|definition| definition.name == "aged_unbilled")
        .unwrap();
    assert_eq!(definition.key, 'b');
    assert_eq!(definition.title, "Aged unbilled");
    assert_eq!(definition.group.name(), "worklist");
    assert_eq!(definition.permission, Permission::ClaimView);
    assert_eq!(definition.default_period, DefaultPeriod::None);
    assert!(definition.filters.is_empty());
    assert!(definition.group_by.is_empty());
    let report = listed(&books);
    assert_eq!(report.name, "aged_unbilled");
    assert_eq!(report.title, "Aged unbilled");
    assert_eq!(report.generated_at, books.db.now_utc());
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert!(!report.drilled);
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report.columns,
        vec![
            column("patient", "Patient", ColumnKind::Text, None, true),
            column(
                "service_date",
                "Service date",
                ColumnKind::Date,
                None,
                false
            ),
            column("code", "Code", ColumnKind::Text, None, false),
            column(
                "fee",
                "Fee",
                ColumnKind::Money,
                Some("the procedure's fee"),
                false
            ),
            column("carrier", "Carrier", ColumnKind::Text, None, false),
            column("plan", "Plan", ColumnKind::Text, None, false),
            column("days_old", "Days old", ColumnKind::Count, None, false),
            column("limit", "Filing limit", ColumnKind::Count, None, false),
            column("days_left", "Days left", ColumnKind::Count, None, false),
        ]
    );
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: "Listed".to_string(),
                text: LISTED.to_string(),
            },
            Definition {
                term: "Days old".to_string(),
                text: DAYS_OLD.to_string(),
            },
            Definition {
                term: "Days left".to_string(),
                text: DAYS_LEFT.to_string(),
            },
        ]
    );
    assert_eq!(keys(&report), vec![aged.as_str(), young.as_str()]);
    assert_row(
        &report.rows[0],
        &aged,
        &moss.patient_id,
        cells(
            "Moss, Lina",
            AGED_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(AGED_FEE, 197, Some(LIMIT), Some(-107)),
        ),
    );
    assert_row(
        &report.rows[1],
        &young,
        &chen.patient_id,
        cells(
            "Chen, Wei",
            FORTY_FIVE_ON,
            "T0002",
            "Cigna",
            "DHMO",
            figure(YOUNG_FEE, 45, Some(LIMIT), Some(45)),
        ),
    );
    assert_eq!(report.totals, Some(fee_total(AGED_FEE + YOUNG_FEE)));
}

#[test]
fn the_last_day_of_the_limit_shows_zero_days_left_and_the_day_after_shows_minus_one() {
    let books = september_fifteenth();
    delta(&books, Some(LIMIT));
    let eve = person(&books, "eve", "Eve", "Edge");
    cover(
        &books,
        "01JA0000000000000000000C30",
        &eve,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    let past = complete_at(
        &books,
        "past",
        &eve.chart_id,
        CODE,
        DAY_PAST,
        PRAKARI_OFFICE,
        Some(LAST_FEE),
    );
    let earlier = complete_at(
        &books,
        "earlier",
        &eve.chart_id,
        CODE,
        LAST_DAY,
        PRAKARI_OFFICE,
        Some(TIE_EARLY_FEE),
    );
    let later = complete_at(
        &books,
        "later",
        &eve.chart_id,
        CODE,
        LAST_DAY,
        PRAKARI_OFFICE,
        Some(TIE_LATE_FEE),
    );
    let mut tied = [earlier.clone(), later.clone()];
    tied.sort();
    let fee_of = |id: &str| {
        if id == earlier {
            TIE_EARLY_FEE
        } else {
            TIE_LATE_FEE
        }
    };
    let report = listed(&books);
    assert_eq!(
        keys(&report),
        vec![past.as_str(), tied[0].as_str(), tied[1].as_str()]
    );
    assert_row(
        &report.rows[0],
        &past,
        &eve.patient_id,
        cells(
            "Edge, Eve",
            DAY_PAST,
            "T0002",
            "Delta",
            "PPO",
            figure(LAST_FEE, 91, Some(LIMIT), Some(-1)),
        ),
    );
    assert_row(
        &report.rows[1],
        &tied[0],
        &eve.patient_id,
        cells(
            "Edge, Eve",
            LAST_DAY,
            "T0002",
            "Delta",
            "PPO",
            figure(fee_of(&tied[0]), 90, Some(LIMIT), Some(0)),
        ),
    );
    assert_row(
        &report.rows[2],
        &tied[1],
        &eve.patient_id,
        cells(
            "Edge, Eve",
            LAST_DAY,
            "T0002",
            "Delta",
            "PPO",
            figure(fee_of(&tied[1]), 90, Some(LIMIT), Some(0)),
        ),
    );
    assert_eq!(
        report.totals,
        Some(fee_total(LAST_FEE + TIE_EARLY_FEE + TIE_LATE_FEE))
    );
}

#[test]
fn a_draft_claim_keeps_the_procedure_listed_and_a_submitted_claim_removes_it() {
    let books = september_fifteenth();
    delta(&books, Some(LIMIT));
    let dora = person(&books, "dora", "Dora", "Draft");
    cover(
        &books,
        "01JA0000000000000000000C40",
        &dora,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    let procedure_id = complete_at(
        &books,
        "drafted",
        &dora.chart_id,
        CODE,
        AGED_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    file_billing_identifiers(&books.db);
    assert_eq!(keys(&listed(&books)), vec![procedure_id.as_str()]);
    let claim_id = claim_for(
        &books,
        "draft-claim",
        &dora.chart_id,
        "01JA0000000000000000000C40",
        &procedure_id,
    );
    assert_eq!(claim_lines(&books, &procedure_id), 1);
    assert_eq!(
        claim_column(&books, &claim_id, "status").as_deref(),
        Some("created")
    );
    assert_eq!(claim_column(&books, &claim_id, "submitted_at"), None);
    let drafted = listed(&books);
    assert_eq!(keys(&drafted), vec![procedure_id.as_str()]);
    assert_eq!(drafted.rows[0].cells[7], Cell::Number(LIMIT));
    assert_eq!(drafted.rows[0].cells[8], Cell::Number(-107));
    submit_with_override(&books, "draft-submit", &claim_id);
    assert_eq!(
        claim_column(&books, &claim_id, "status").as_deref(),
        Some("submitted")
    );
    assert!(claim_column(&books, &claim_id, "submitted_at").is_some());
    let submitted = listed(&books);
    assert_eq!(keys(&submitted), Vec::<&str>::new());
    assert_eq!(submitted.totals, Some(fee_total(0)));
}

#[test]
fn a_discarded_claim_puts_the_procedure_back_on_the_list() {
    let books = september_fifteenth();
    delta(&books, Some(LIMIT));
    let bree = person(&books, "bree", "Bree", "Back");
    let tess = person(&books, "tess", "Tess", "Toss");
    let cora = person(&books, "cora", "Cora", "Closed");
    cover(
        &books,
        "01JA0000000000000000000C50",
        &bree,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C51",
        &tess,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C52",
        &cora,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    let returned = complete_at(
        &books,
        "returned",
        &bree.chart_id,
        CODE,
        AGED_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let tossed = complete_at(
        &books,
        "tossed",
        &tess.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(DRAFT_FEE),
    );
    let closed = complete_at(
        &books,
        "closed-proc",
        &cora.chart_id,
        CODE,
        LAST_DAY,
        PRAKARI_OFFICE,
        Some(CLOSED_FEE),
    );
    file_billing_identifiers(&books.db);
    assert_eq!(
        keys(&listed(&books)),
        vec![returned.as_str(), closed.as_str(), tossed.as_str()]
    );
    let tossed_claim = claim_for(
        &books,
        "toss-claim",
        &tess.chart_id,
        "01JA0000000000000000000C51",
        &tossed,
    );
    claims::discard_claim(&books.db, &request("toss-discard", "hash"), &tossed_claim).unwrap();
    assert_eq!(claim_lines(&books, &tossed), 1);
    assert_eq!(
        claim_column(&books, &tossed_claim, "status").as_deref(),
        Some("discarded")
    );
    assert_eq!(claim_column(&books, &tossed_claim, "submitted_at"), None);
    assert!(keys(&listed(&books)).contains(&tossed.as_str()));
    let returned_claim = claim_for(
        &books,
        "return-claim",
        &bree.chart_id,
        "01JA0000000000000000000C50",
        &returned,
    );
    submit_with_override(&books, "return-submit", &returned_claim);
    assert!(!keys(&listed(&books)).contains(&returned.as_str()));
    let closed_claim = claim_for(
        &books,
        "close-claim",
        &cora.chart_id,
        "01JA0000000000000000000C52",
        &closed,
    );
    claims::submit_claim_paper(&books.db, &request("close-submit", "hash"), &closed_claim).unwrap();
    claims::close_claim(&books.db, &request("close", "hash"), &closed_claim).unwrap();
    assert_eq!(
        claim_column(&books, &closed_claim, "status").as_deref(),
        Some("closed")
    );
    assert!(claim_column(&books, &closed_claim, "submitted_at").is_some());
    assert_eq!(keys(&listed(&books)), vec![tossed.as_str()]);
    execute(
        &books.db,
        "UPDATE claim SET status = 'discarded' WHERE id = ?1",
        [&returned_claim],
    );
    assert_eq!(
        claim_column(&books, &returned_claim, "status").as_deref(),
        Some("discarded")
    );
    assert!(claim_column(&books, &returned_claim, "submitted_at").is_some());
    assert_eq!(claim_lines(&books, &returned), 1);
    let report = listed(&books);
    assert_eq!(keys(&report), vec![returned.as_str(), tossed.as_str()]);
    assert!(!keys(&report).contains(&closed.as_str()));
    assert_row(
        &report.rows[0],
        &returned,
        &bree.patient_id,
        cells(
            "Back, Bree",
            AGED_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(AGED_FEE, 197, Some(LIMIT), Some(-107)),
        ),
    );
    assert_eq!(report.totals, Some(fee_total(AGED_FEE + DRAFT_FEE)));
}

#[test]
fn procedures_with_no_fee_no_coverage_or_entered_in_error_are_not_listed() {
    let books = september_fifteenth();
    delta(&books, Some(LIMIT));
    let lila = person(&books, "lila", "Lila", "Listed");
    let gina = person(&books, "gina", "Gina", "Gap");
    let nina = person(&books, "nina", "Nina", "None");
    cover(
        &books,
        "01JA0000000000000000000C60",
        &lila,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C61",
        &gina,
        PPO,
        "primary",
        "2020-01-01",
        Some(FORTY_FIVE_ON),
    );
    let listed_id = complete_at(
        &books,
        "listed",
        &lila.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let mistaken = complete_at(
        &books,
        "mistaken",
        &lila.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "hash"),
        ClinicalStream::Procedure(&mistaken),
        "wrong patient",
    )
    .unwrap();
    insert_code(&books.db, ZERO_CODE, "TZERO");
    insert_fee(&books.db, PRACTICE_SCHEDULE, ZERO_CODE, Some(0));
    let zero = complete_at(
        &books,
        "zero",
        &lila.chart_id,
        ZERO_CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        None,
    );
    insert_code(&books.db, NULL_CODE, "TNULL");
    let missing_fee = complete_at(
        &books,
        "unpriced",
        &lila.chart_id,
        NULL_CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        None,
    );
    let ended = complete_at(
        &books,
        "ended",
        &gina.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let bare = complete_at(
        &books,
        "bare",
        &nina.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let report = listed(&books);
    assert_eq!(keys(&report), vec![listed_id.as_str()]);
    assert!(!keys(&report).contains(&zero.as_str()));
    assert!(!keys(&report).contains(&missing_fee.as_str()));
    assert!(!keys(&report).contains(&mistaken.as_str()));
    assert!(!keys(&report).contains(&ended.as_str()));
    assert!(!keys(&report).contains(&bare.as_str()));
    assert_row(
        &report.rows[0],
        &listed_id,
        &lila.patient_id,
        cells(
            "Listed, Lila",
            FORTY_FIVE_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(AGED_FEE, 45, Some(LIMIT), Some(45)),
        ),
    );
    assert_eq!(report.totals, Some(fee_total(AGED_FEE)));
}

#[test]
fn a_plan_with_no_filing_limit_is_listed_last_with_empty_limit_cells() {
    let books = september_fifteenth();
    carrier(&books, WIDE_CARRIER, "Wide");
    plan(&books, WIDE_PLAN, WIDE_CARRIER, "Long", Some(WIDE_LIMIT));
    delta(&books, Some(LIMIT));
    carrier(&books, OPEN_CARRIER, "Open");
    plan(&books, OPEN_PLAN, OPEN_CARRIER, "None", None);
    let willa = person(&books, "willa", "Willa", "Wide");
    let della = person(&books, "della", "Della", "Narrow");
    let omar = person(&books, "omar", "Omar", "Open");
    cover(
        &books,
        "01JA0000000000000000000C70",
        &willa,
        WIDE_PLAN,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C71",
        &della,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C72",
        &omar,
        OPEN_PLAN,
        "primary",
        "2020-01-01",
        None,
    );
    let older_same_left = complete_at(
        &books,
        "wide",
        &willa.chart_id,
        CODE,
        SAME_LEFT_ON,
        PRAKARI_OFFICE,
        Some(WIDE_FEE),
    );
    let newer_same_left = complete_at(
        &books,
        "narrow",
        &della.chart_id,
        CODE,
        FORTY_FIVE_ON,
        PRAKARI_OFFICE,
        Some(NARROW_FEE),
    );
    let unlimited = complete_at(
        &books,
        "open",
        &omar.chart_id,
        CODE,
        OLDEST_ON,
        PRAKARI_OFFICE,
        Some(OPEN_FEE),
    );
    let report = listed(&books);
    assert_eq!(
        keys(&report),
        vec![
            older_same_left.as_str(),
            newer_same_left.as_str(),
            unlimited.as_str()
        ]
    );
    assert_row(
        &report.rows[0],
        &older_same_left,
        &willa.patient_id,
        cells(
            "Wide, Willa",
            SAME_LEFT_ON,
            "T0002",
            "Wide",
            "Long",
            figure(WIDE_FEE, 135, Some(WIDE_LIMIT), Some(45)),
        ),
    );
    assert_row(
        &report.rows[1],
        &newer_same_left,
        &della.patient_id,
        cells(
            "Narrow, Della",
            FORTY_FIVE_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(NARROW_FEE, 45, Some(LIMIT), Some(45)),
        ),
    );
    assert_row(
        &report.rows[2],
        &unlimited,
        &omar.patient_id,
        cells(
            "Open, Omar",
            OLDEST_ON,
            "T0002",
            "Open",
            "None",
            figure(OPEN_FEE, 243, None, None),
        ),
    );
    assert_eq!(report.rows[2].cells[7], Cell::Empty);
    assert_eq!(report.rows[2].cells[8], Cell::Empty);
    assert_eq!(
        report.totals,
        Some(fee_total(WIDE_FEE + NARROW_FEE + OPEN_FEE))
    );
}

#[test]
fn rows_at_an_office_the_reader_lacks_are_dropped() {
    let books = offices_split_the_day();
    insert_prakari_chicago_office(&books.db);
    assert_eq!(books.db.now_utc().date(), date(UTC_DAY));
    assert_eq!(local_day(&books, PRAKARI_OFFICE), date(TODAY));
    assert_eq!(local_day(&books, PRAKARI_CHICAGO_OFFICE), date(UTC_DAY));
    delta(&books, Some(LIMIT));
    let nora = person(&books, "nora", "Nora", "North");
    let sol = person(&books, "sol", "Sol", "South");
    cover(
        &books,
        "01JA0000000000000000000C80",
        &nora,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    cover(
        &books,
        "01JA0000000000000000000C81",
        &sol,
        PPO,
        "primary",
        "2020-01-01",
        None,
    );
    let north = complete_at(
        &books,
        "north",
        &nora.chart_id,
        CODE,
        AGED_ON,
        PRAKARI_OFFICE,
        Some(AGED_FEE),
    );
    let south = complete_at(
        &books,
        "south",
        &sol.chart_id,
        CODE,
        AGED_ON,
        PRAKARI_CHICAGO_OFFICE,
        Some(SOUTH_FEE),
    );
    limited(
        &books,
        NORTH_ONLY,
        Permission::ClaimView,
        Some(PRAKARI_OFFICE),
    );
    let denver_only = reader(NORTH_ONLY);
    assert!(names_of(&books, &denver_only).contains(&"aged_unbilled".to_string()));
    let held = worklist(&books, &denver_only, &ReportRequest::default());
    assert_eq!(keys(&held), vec![north.as_str()]);
    assert_row(
        &held.rows[0],
        &north,
        &nora.patient_id,
        cells(
            "North, Nora",
            AGED_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(AGED_FEE, 197, Some(LIMIT), Some(-107)),
        ),
    );
    assert_eq!(held.totals, Some(fee_total(AGED_FEE)));
    let hidden = worklist(
        &books,
        &denver_only,
        &office_request(PRAKARI_CHICAGO_OFFICE),
    );
    assert_eq!(keys(&hidden), Vec::<&str>::new());
    assert_eq!(hidden.totals, Some(fee_total(0)));
    let both = listed(&books);
    assert_eq!(keys(&both), vec![south.as_str(), north.as_str()]);
    assert_row(
        &both.rows[0],
        &south,
        &sol.patient_id,
        cells(
            "South, Sol",
            AGED_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(SOUTH_FEE, 198, Some(LIMIT), Some(-108)),
        ),
    );
    assert_row(
        &both.rows[1],
        &north,
        &nora.patient_id,
        cells(
            "North, Nora",
            AGED_ON,
            "T0002",
            "Delta",
            "PPO",
            figure(AGED_FEE, 197, Some(LIMIT), Some(-107)),
        ),
    );
    let chicago = worklist(&books, &READER, &office_request(PRAKARI_CHICAGO_OFFICE));
    assert_eq!(keys(&chicago), vec![south.as_str()]);
    assert_eq!(chicago.office_id.as_deref(), Some(PRAKARI_CHICAGO_OFFICE));
    assert_eq!(chicago.rows[0].cells[6], Cell::Number(198));
    assert_eq!(chicago.rows[0].cells[8], Cell::Number(-108));
}

#[test]
fn the_worklist_is_hidden_without_claim_view() {
    let books = september_fifteenth();
    limited(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);
    limited(&books, CLAIM_VIEW_ONLY, Permission::ClaimView, None);
    let production_only = reader(PRODUCTION_ONLY);
    let claim_view = reader(CLAIM_VIEW_ONLY);
    assert!(!names_of(&books, &production_only).contains(&"aged_unbilled".to_string()));
    assert!(names_of(&books, &claim_view).contains(&"aged_unbilled".to_string()));
    assert!(names_of(&books, &READER).contains(&"aged_unbilled".to_string()));
    let before = aged_audits(&books);
    let unknown = catalog::run_report(
        &books.db,
        &production_only,
        "nonesuch",
        &ReportRequest::default(),
    );
    assert!(matches!(unknown, Err(ReportError::NotFound)));
    assert_eq!(aged_audits(&books), before);
    let hidden = catalog::run_report(
        &books.db,
        &production_only,
        "aged_unbilled",
        &ReportRequest::default(),
    );
    assert!(matches!(hidden, Err(ReportError::NotFound)));
    assert_eq!(
        aged_audits(&books),
        vec![(
            "aged_unbilled".to_string(),
            Some("claim.view".to_string()),
            "denied".to_string(),
        )]
    );
    assert!(listed(&books).rows.is_empty());
}
