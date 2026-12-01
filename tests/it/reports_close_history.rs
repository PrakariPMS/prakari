use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::close;
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, ReportError, ReportGroup,
    ReportRequest, Row,
};

const CLOSER_A: &str = "01JA0000000000000000000320";
const CLOSER_B: &str = "01JA0000000000000000000321";
const CLOSER_ROLE: &str = "test-role-close-history-closer";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000322";
const FINANCIAL_ROLE: &str = "test-role-close-history-financial";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000323";
const PRODUCTION_ROLE: &str = "test-role-close-history-production";
const AUCKLAND_BUILDING: &str = "01JA0000000000000000000324";
const AUCKLAND_OFFICE: &str = "01JA0000000000000000000325";

fn utc_instant(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(year, month, day, hour, minute, second)
            .unwrap(),
    )
}

fn fixture() -> Books {
    let books = books();
    create_role(
        &books.db,
        CLOSER_ROLE,
        "Closer",
        &[Permission::MoneyClosePeriod],
    );
    insert_user(&books.db, CLOSER_A, "Maren Vance");
    assign_role(&books.db, CLOSER_A, CLOSER_ROLE, None);
    insert_user(&books.db, CLOSER_B, "Devon Patel");
    assign_role(&books.db, CLOSER_B, CLOSER_ROLE, None);
    create_role(
        &books.db,
        FINANCIAL_ROLE,
        "Financial only",
        &[Permission::ReportFinancial],
    );
    insert_user(&books.db, FINANCIAL_ONLY, "Financial Reader");
    assign_role(
        &books.db,
        FINANCIAL_ONLY,
        FINANCIAL_ROLE,
        Some(PRAKARI_OFFICE),
    );
    create_role(
        &books.db,
        PRODUCTION_ROLE,
        "Production only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, PRODUCTION_ONLY, "Production Reader");
    assign_role(&books.db, PRODUCTION_ONLY, PRODUCTION_ROLE, None);
    books
}

fn close_as(books: &Books, user_id: &str, key: &str, through: &str) {
    journal::close_period(
        &books.db,
        &request_by(user_id, key, "hash"),
        PRAKARI_PRACTICE,
        date(through),
    )
    .unwrap();
}

fn day_row(
    day: &str,
    closed_by: &str,
    closed_at: Option<&str>,
    closed_through: Option<&str>,
) -> Row {
    Row {
        key: day.to_string(),
        cells: vec![
            Cell::Text(day.to_string()),
            Cell::Text(closed_by.to_string()),
            closed_at.map_or(Cell::Empty, |value| Cell::Text(value.to_string())),
            closed_through.map_or(Cell::Empty, |value| Cell::Text(value.to_string())),
        ],
        drill: None,
        patient_id: None,
    }
}

fn expected_columns() -> Vec<Column> {
    [
        ("day", "Day", ColumnKind::Date),
        ("closed_by", "Closed by", ColumnKind::Text),
        ("closed_at", "Closed at", ColumnKind::Text),
        ("closed_through", "Closed through", ColumnKind::Date),
    ]
    .into_iter()
    .map(|(key, label, kind)| Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi: false,
    })
    .collect()
}

#[test]
fn each_day_shows_the_user_whose_close_first_covered_it_and_when() {
    let mut books = fixture();
    books.db.set_clock(utc_instant(2026, 11, 3, 21, 15, 0));
    close_as(&books, CLOSER_A, "close-1", "2026-11-03");

    books.db.set_clock(utc_instant(2026, 11, 6, 16, 40, 0));
    close_as(&books, CLOSER_B, "close-2", "2026-11-05");

    books.db.set_clock(utc_instant(2026, 11, 7, 18, 5, 0));
    close_as(&books, CLOSER_A, "close-3", "2026-11-05");

    books.db.set_clock(utc_instant(2026, 11, 7, 19, 0, 0));
    let report = catalog::run_report(
        &books.db,
        &Reader {
            user_id: FINANCIAL_ONLY,
        },
        "close_history",
        &ReportRequest::default(),
    )
    .unwrap();

    assert_eq!(report.name, "close_history");
    assert_eq!(report.title, "Close history");
    assert_eq!(
        report.period,
        Some(Period {
            from: NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
            to: NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
            label: "Nov 1 to Nov 30, 2026".to_string(),
        })
    );
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert_eq!(report.columns, expected_columns());
    assert_eq!(report.totals, None);
    assert_eq!(report.totals_drill, None);
    assert!(!report.drilled);
    assert_eq!(
        report.definitions,
        vec![Definition {
            term: "Closed by".to_string(),
            text: "The person whose close first covered the day. A close through a later date covers every open day up to it.".to_string(),
        }]
    );
    assert_eq!(
        report.rows,
        vec![
            day_row(
                "2026-11-01",
                "Maren Vance",
                Some("2026-11-03 14:15:00"),
                Some("2026-11-03")
            ),
            day_row(
                "2026-11-02",
                "Maren Vance",
                Some("2026-11-03 14:15:00"),
                Some("2026-11-03")
            ),
            day_row(
                "2026-11-03",
                "Maren Vance",
                Some("2026-11-03 14:15:00"),
                Some("2026-11-03")
            ),
            day_row(
                "2026-11-04",
                "Devon Patel",
                Some("2026-11-06 09:40:00"),
                Some("2026-11-05")
            ),
            day_row(
                "2026-11-05",
                "Devon Patel",
                Some("2026-11-06 09:40:00"),
                Some("2026-11-05")
            ),
            day_row("2026-11-06", "Not closed", None, None),
            day_row("2026-11-07", "Not closed", None, None),
        ]
    );

    let future_only = catalog::run_report(
        &books.db,
        &Reader {
            user_id: FINANCIAL_ONLY,
        },
        "close_history",
        &ReportRequest {
            from: Some(date("2026-11-08")),
            to: Some(date("2026-11-10")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(future_only.rows.is_empty());
}

#[test]
fn closed_at_is_practice_local_time() {
    let mut books = fixture();
    execute(
        &books.db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '1 Queen Street', 'Auckland', 'AKL', '1010', 'Pacific/Auckland')",
        [AUCKLAND_BUILDING],
    );
    insert_prakari_office(
        &books.db,
        AUCKLAND_OFFICE,
        PRAKARI_PRACTICE,
        AUCKLAND_BUILDING,
    );
    books.db.set_clock(utc_instant(2026, 11, 5, 3, 25, 40));
    close_as(&books, CLOSER_A, "close-late-evening", "2026-11-04");

    let report = catalog::run_report(
        &books.db,
        &Reader {
            user_id: FINANCIAL_ONLY,
        },
        "close_history",
        &ReportRequest {
            from: Some(date("2026-11-04")),
            to: Some(date("2026-11-05")),
            office_id: Some(AUCKLAND_OFFICE.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();

    assert_eq!(report.office_id, None);
    assert_eq!(
        report.rows,
        vec![day_row(
            "2026-11-04",
            "Maren Vance",
            Some("2026-11-04 20:25:40"),
            Some("2026-11-04"),
        )]
    );
}

fn close_history_rows(books: &Books) -> Vec<Row> {
    catalog::run_report(
        &books.db,
        &Reader {
            user_id: FINANCIAL_ONLY,
        },
        "close_history",
        &ReportRequest::default(),
    )
    .unwrap()
    .rows
}

#[test]
fn a_reopened_day_reads_not_closed_until_the_second_close_names_its_closer() {
    let mut books = fixture();
    books.db.set_clock(utc_instant(2026, 11, 5, 21, 15, 0));
    close_as(&books, CLOSER_A, "close-1", "2026-11-05");

    books.db.set_clock(utc_instant(2026, 11, 6, 15, 0, 0));
    close::reopen_period(
        &books.db,
        &request_by(CLOSER_B, "reopen-1", "hash"),
        date("2026-11-03"),
        "Payment keyed to the wrong patient",
    )
    .unwrap();

    books.db.set_clock(utc_instant(2026, 11, 6, 16, 0, 0));
    let first_closer_kept_and_reopened_days_open = vec![
        day_row(
            "2026-11-01",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-02",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-03",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row("2026-11-04", "Not closed", None, None),
        day_row("2026-11-05", "Not closed", None, None),
        day_row("2026-11-06", "Not closed", None, None),
    ];
    assert_eq!(
        close_history_rows(&books),
        first_closer_kept_and_reopened_days_open
    );

    close_as(&books, CLOSER_B, "close-2", "2026-11-05");

    let second_closer_covers_the_reopened_days = vec![
        day_row(
            "2026-11-01",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-02",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-03",
            "Maren Vance",
            Some("2026-11-05 14:15:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-04",
            "Devon Patel",
            Some("2026-11-06 09:00:00"),
            Some("2026-11-05"),
        ),
        day_row(
            "2026-11-05",
            "Devon Patel",
            Some("2026-11-06 09:00:00"),
            Some("2026-11-05"),
        ),
        day_row("2026-11-06", "Not closed", None, None),
    ];
    assert_eq!(
        close_history_rows(&books),
        second_closer_covers_the_reopened_days
    );
}

#[test]
fn a_reader_without_report_financial_does_not_see_close_history() {
    let books = fixture();
    let without = Reader {
        user_id: PRODUCTION_ONLY,
    };
    let with = Reader {
        user_id: FINANCIAL_ONLY,
    };

    let hidden_index = catalog::index(&books.db, &without).unwrap();
    assert!(!hidden_index.iter().any(|def| def.name == "close_history"));

    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let outcome = catalog::run_report(
        &books.db,
        &without,
        "close_history",
        &ReportRequest::default(),
    );
    assert!(matches!(outcome, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
    let denied: (String, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, permission, outcome FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "close_history".to_string(),
            Some("report.financial".to_string()),
            "denied".to_string(),
        )
    );

    let shown_index = catalog::index(&books.db, &with).unwrap();
    assert!(!shown_index.iter().any(|def| def.name == "close_history"));
    let def = catalog::DAY_END_REPORTS
        .iter()
        .copied()
        .find(|def| def.name == "close_history")
        .unwrap();
    assert_eq!(def.key, 'h');
    assert_eq!(def.title, "Close history");
    assert_eq!(def.group, ReportGroup::Money);
    assert_eq!(def.permission, Permission::ReportFinancial);
    assert_eq!(def.default_period, DefaultPeriod::ThisMonth);
    assert!(def.filters.is_empty());
    assert!(def.group_by.is_empty());
    assert!(
        catalog::run_report(&books.db, &with, "close_history", &ReportRequest::default()).is_ok()
    );
}
