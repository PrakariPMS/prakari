use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::permissions::Permission;
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{
    Cell, Column, ColumnKind, PeriodName, Report, ReportError, ReportRequest, Row,
};
use rusqlite::params;

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const CROWN_FEE: i64 = 145_000;
const AUDIT_VIEWER: &str = "01JA0000000000000000000701";
const NO_PHI_EXPORT_USER: &str = "01JA0000000000000000000702";
const OFFICE_SCOPED_PHI_USER: &str = "01JA0000000000000000000703";
const PRACTICE_PHI_USER: &str = "01JA0000000000000000000704";
const LIMITED_USER: &str = "01JA0000000000000000000705";
const OCTOBER_START: &str = "2026-10-01";
const OCTOBER_END: &str = "2026-10-31";

fn export_books() -> Books {
    let books = books();
    set_practice_fee(&books.db, CROWN_FEE);
    books
}

fn post_crown(books: &Books, key: &str, chart_id: &str, on: &str) -> String {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: date(on),
            provider_id: GRACE,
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
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    procedure_id
}

fn user_with_permissions(
    books: &Books,
    user_id: &str,
    name: &str,
    role_id: &str,
    permissions: &[Permission],
    office_id: Option<&str>,
) -> Reader<'static> {
    insert_user(&books.db, user_id, name);
    create_role(&books.db, role_id, name, permissions);
    assign_role(&books.db, user_id, role_id, office_id);
    let leaked: &'static str = Box::leak(user_id.to_string().into_boxed_str());
    Reader { user_id: leaked }
}

struct RawExport<'a> {
    id: &'a str,
    position: i64,
    occurred_at: &'a str,
    user_id: &'a str,
    report: &'a str,
    query: &'a str,
    row_count: i64,
    columns: &'a str,
    phi: i64,
}

fn insert_raw_export(books: &Books, row: &RawExport) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "INSERT INTO report_export \
         (id, position, occurred_at, user_id, report, query, row_count, columns, phi) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.id,
            row.position,
            row.occurred_at,
            row.user_id,
            row.report,
            row.query,
            row.row_count,
            row.columns,
            row.phi
        ],
    )
}

fn october() -> ReportRequest {
    ReportRequest {
        from: Some(date(OCTOBER_START)),
        to: Some(date(OCTOBER_END)),
        ..ReportRequest::default()
    }
}

#[test]
fn report_export_schema_enforces_index_checks_default_threshold_and_immutability_triggers() {
    let books = export_books();
    let default_threshold: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT export_alert_rows FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(default_threshold, 500);
    for invalid in [0_i64, -1] {
        assert!(
            books
                .db
                .conn()
                .execute(
                    "UPDATE practice SET export_alert_rows = ?1 WHERE id = ?2",
                    params![invalid, PRAKARI_PRACTICE],
                )
                .is_err(),
            "expected CHECK to reject {invalid}"
        );
    }

    let index_cols: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('report_export_user') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(index_cols, vec!["user_id".to_string()]);
    let index_table: String = books
        .db
        .conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_schema WHERE type = 'index' AND name = 'report_export_user'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_table, "report_export");

    assert!(
        insert_raw_export(
            &books,
            &RawExport {
                id: "01JA000000000000000000E001",
                position: 0,
                occurred_at: "2026-10-15T12:00:00.000Z",
                user_id: PRAKARI_ACTOR,
                report: "production",
                query: "",
                row_count: 1,
                columns: "[\"Provider\"]",
                phi: 0,
            },
        )
        .is_err()
    );
    assert!(
        insert_raw_export(
            &books,
            &RawExport {
                id: "01JA000000000000000000E002",
                position: 1,
                occurred_at: "2026-10-15T12:00:00.000Z",
                user_id: PRAKARI_ACTOR,
                report: "",
                query: "",
                row_count: 1,
                columns: "[\"Provider\"]",
                phi: 0,
            },
        )
        .is_err()
    );
    assert!(
        insert_raw_export(
            &books,
            &RawExport {
                id: "01JA000000000000000000E003",
                position: 1,
                occurred_at: "2026-10-15T12:00:00.000Z",
                user_id: PRAKARI_ACTOR,
                report: "production",
                query: "",
                row_count: -1,
                columns: "[\"Provider\"]",
                phi: 0,
            },
        )
        .is_err()
    );
    assert!(
        insert_raw_export(
            &books,
            &RawExport {
                id: "01JA000000000000000000E004",
                position: 1,
                occurred_at: "2026-10-15T12:00:00.000Z",
                user_id: PRAKARI_ACTOR,
                report: "production",
                query: "",
                row_count: 1,
                columns: "[\"Provider\"]",
                phi: 2,
            },
        )
        .is_err()
    );

    insert_raw_export(
        &books,
        &RawExport {
            id: "01JA000000000000000000E010",
            position: 1,
            occurred_at: "2026-10-15T12:00:00.000Z",
            user_id: PRAKARI_ACTOR,
            report: "production",
            query: "period=this_month",
            row_count: 12,
            columns: "[\"Provider\",\"Gross\"]",
            phi: 0,
        },
    )
    .unwrap();
    assert!(
        insert_raw_export(
            &books,
            &RawExport {
                id: "01JA000000000000000000E011",
                position: 1,
                occurred_at: "2026-10-15T12:00:00.000Z",
                user_id: PRAKARI_ACTOR,
                report: "production",
                query: "",
                row_count: 1,
                columns: "[\"Provider\"]",
                phi: 0,
            },
        )
        .is_err()
    );

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE report_export SET row_count = 0 WHERE id = '01JA000000000000000000E010'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(
        update_err.contains("report export is immutable"),
        "{update_err}"
    );

    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM report_export WHERE id = '01JA000000000000000000E010'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(
        delete_err.contains("report export is immutable"),
        "{delete_err}"
    );
}

#[test]
fn to_csv_formats_each_kind_escapes_rfc4180_omits_totals_and_filters_phi_columns() {
    let report = Report {
        name: "sample".to_string(),
        title: "Sample".to_string(),
        generated_at: chrono::DateTime::parse_from_rfc3339("2026-10-15T18:00:00Z")
            .unwrap()
            .naive_utc(),
        period: None,
        office_id: None,
        filters: Vec::new(),
        columns: vec![
            Column {
                key: "patient".to_string(),
                label: "Patient".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: true,
            },
            Column {
                key: "note".to_string(),
                label: "Note, \"raw\"".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "day".to_string(),
                label: "Date".to_string(),
                kind: ColumnKind::Date,
                basis: None,
                phi: false,
            },
            Column {
                key: "amount".to_string(),
                label: "Amount".to_string(),
                kind: ColumnKind::Money,
                basis: None,
                phi: false,
            },
            Column {
                key: "rate".to_string(),
                label: "Rate".to_string(),
                kind: ColumnKind::Percent,
                basis: None,
                phi: false,
            },
            Column {
                key: "visits".to_string(),
                label: "Visits".to_string(),
                kind: ColumnKind::Count,
                basis: None,
                phi: false,
            },
        ],
        rows: vec![
            Row {
                key: "r1".to_string(),
                cells: vec![
                    Cell::Text("Vega, Marisol".to_string()),
                    Cell::Text("Line \"A\"\nLine B".to_string()),
                    Cell::Text("2026-10-05".to_string()),
                    Cell::Number(123_450),
                    Cell::Number(8_570),
                    Cell::Number(14),
                ],
                drill: None,
                patient_id: None,
            },
            Row {
                key: "r2".to_string(),
                cells: vec![
                    Cell::Text("Mbeki, Owen".to_string()),
                    Cell::Text("plain".to_string()),
                    Cell::Empty,
                    Cell::Number(-250),
                    Cell::Number(8_575),
                    Cell::Number(0),
                ],
                drill: None,
                patient_id: None,
            },
            Row {
                key: "r3".to_string(),
                cells: vec![
                    Cell::Text("Kovacs, Cora".to_string()),
                    Cell::Empty,
                    Cell::Text("2026-10-09".to_string()),
                    Cell::Number(5),
                    Cell::Number(-1_250),
                    Cell::Number(3),
                ],
                drill: None,
                patient_id: None,
            },
        ],
        totals: Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(123_205),
            Cell::Empty,
            Cell::Number(17),
        ]),
        totals_drill: None,
        definitions: Vec::new(),
        drilled: false,
    };

    let with_phi = catalog::to_csv(&report, true);
    assert_eq!(
        with_phi,
        concat!(
            "Patient,\"Note, \"\"raw\"\"\",Date,Amount,Rate,Visits\r\n",
            "\"Vega, Marisol\",\"Line \"\"A\"\"\nLine B\",2026-10-05,1234.50,85.7,14\r\n",
            "\"Mbeki, Owen\",plain,,-2.50,85.8,0\r\n",
            "\"Kovacs, Cora\",,2026-10-09,0.05,-12.5,3\r\n",
        )
    );

    let without_phi = catalog::to_csv(&report, false);
    assert_eq!(
        without_phi,
        concat!(
            "\"Note, \"\"raw\"\"\",Date,Amount,Rate,Visits\r\n",
            "\"Line \"\"A\"\"\nLine B\",2026-10-05,1234.50,85.7,14\r\n",
            "plain,,-2.50,85.8,0\r\n",
            ",2026-10-09,0.05,-12.5,3\r\n",
        )
    );
}

#[test]
fn to_csv_preserves_all_fourteen_columns_and_rows_matching_the_report() {
    let columns: Vec<Column> = (1..=14)
        .map(|index| Column {
            key: format!("c{index}"),
            label: format!("Col {index}"),
            kind: if index % 2 == 0 {
                ColumnKind::Count
            } else {
                ColumnKind::Text
            },
            basis: None,
            phi: index == 1,
        })
        .collect();
    let row = Row {
        key: "r1".to_string(),
        cells: (1..=14)
            .map(|index| {
                if index % 2 == 0 {
                    Cell::Number(index * 10)
                } else {
                    Cell::Text(format!("Val {index}"))
                }
            })
            .collect(),
        drill: None,
        patient_id: None,
    };
    let report = Report {
        name: "wide".to_string(),
        title: "Wide".to_string(),
        generated_at: chrono::DateTime::parse_from_rfc3339("2026-10-15T18:00:00Z")
            .unwrap()
            .naive_utc(),
        period: None,
        office_id: None,
        filters: Vec::new(),
        columns,
        rows: vec![row],
        totals: None,
        totals_drill: None,
        definitions: Vec::new(),
        drilled: false,
    };
    let csv = catalog::to_csv(&report, true);
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].split(',').count(), 14);
    assert_eq!(lines[1].split(',').count(), 14);
    assert_eq!(
        lines[0],
        "Col 1,Col 2,Col 3,Col 4,Col 5,Col 6,Col 7,Col 8,Col 9,Col 10,Col 11,Col 12,Col 13,Col 14"
    );
    assert_eq!(
        lines[1],
        "Val 1,20,Val 3,40,Val 5,60,Val 7,80,Val 9,100,Val 11,120,Val 13,140"
    );
}

#[test]
fn export_report_gates_phi_by_practice_wide_phi_export_and_writes_both_audit_rows() {
    let mut books = export_books();
    insert_prakari_chicago_office(&books.db);
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 10, 15, 10, 30, 0)
            .unwrap(),
    ));
    post_crown(&books, "crown-1", &books.chart_id, "2026-10-10");

    let no_phi = user_with_permissions(
        &books,
        NO_PHI_EXPORT_USER,
        "No Phi Reader",
        "no-phi-role",
        &[Permission::ReportProduction],
        None,
    );
    let office_phi = user_with_permissions(
        &books,
        OFFICE_SCOPED_PHI_USER,
        "Office Phi Reader",
        "office-phi-role",
        &[Permission::ReportProduction, Permission::PhiExport],
        Some(NORTH),
    );
    let full_phi = user_with_permissions(
        &books,
        PRACTICE_PHI_USER,
        "Full Phi Reader",
        "full-phi-role",
        &[Permission::ReportProduction, Permission::PhiExport],
        None,
    );

    let drill = ReportRequest {
        from: Some(date(OCTOBER_START)),
        to: Some(date(OCTOBER_END)),
        drill: Some(format!("provider:{GRACE}")),
        ..ReportRequest::default()
    };

    let stripped = catalog::export_report(&books.db, &no_phi, "production", &drill).unwrap();
    assert_eq!(stripped.filename, "production-2026-10-01-2026-10-31.csv");
    assert_eq!(stripped.row_count, 1);
    assert!(!stripped.phi);
    assert_eq!(
        stripped.columns,
        vec!["Service date", "Code", "Tooth", "Fee", "Adjustment", "Net"]
    );
    assert_eq!(
        stripped.csv,
        "Service date,Code,Tooth,Fee,Adjustment,Net\r\n2026-10-10,T0002,,1450.00,0.00,1450.00\r\n"
    );

    let office_stripped =
        catalog::export_report(&books.db, &office_phi, "production", &drill).unwrap();
    assert!(!office_stripped.phi);
    assert!(!office_stripped.columns.iter().any(|col| col == "Patient"));

    let with_phi = catalog::export_report(&books.db, &full_phi, "production", &drill).unwrap();
    assert!(with_phi.phi);
    assert_eq!(
        with_phi.columns,
        vec![
            "Patient",
            "Service date",
            "Code",
            "Tooth",
            "Fee",
            "Adjustment",
            "Net"
        ]
    );
    assert_eq!(
        with_phi.csv,
        "Patient,Service date,Code,Tooth,Fee,Adjustment,Net\r\n\"Lovelace, Ada\",2026-10-10,T0002,,1450.00,0.00,1450.00\r\n"
    );

    let summary_with_phi_holder =
        catalog::export_report(&books.db, &full_phi, "production", &october()).unwrap();
    assert!(!summary_with_phi_holder.phi);
    assert_eq!(
        summary_with_phi_holder.columns,
        vec!["Provider", "Gross", "Adjustments", "Net"]
    );
    assert_eq!(
        summary_with_phi_holder.csv,
        "Provider,Gross,Adjustments,Net\r\nDr. Grace,1450.00,0.00,1450.00\r\n"
    );

    let export_audits: Vec<(String, String, String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, action, target_table, outcome, permission \
             FROM audit_event WHERE action = 'export_report' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        export_audits,
        vec![
            (
                NO_PHI_EXPORT_USER.to_string(),
                "export_report".to_string(),
                "practice".to_string(),
                "success".to_string(),
                None,
            ),
            (
                OFFICE_SCOPED_PHI_USER.to_string(),
                "export_report".to_string(),
                "practice".to_string(),
                "success".to_string(),
                None,
            ),
            (
                PRACTICE_PHI_USER.to_string(),
                "export_report".to_string(),
                "practice".to_string(),
                "success".to_string(),
                None,
            ),
            (
                PRACTICE_PHI_USER.to_string(),
                "export_report".to_string(),
                "practice".to_string(),
                "success".to_string(),
                None,
            ),
        ]
    );

    let stored_exports: Vec<(String, String, String, i64, String, i64)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, report, query, row_count, columns, phi \
             FROM report_export ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let drill_query = format!("from={OCTOBER_START}&to={OCTOBER_END}&drill=provider:{GRACE}");
    let summary_query = format!("from={OCTOBER_START}&to={OCTOBER_END}");
    assert_eq!(
        stored_exports,
        vec![
            (
                NO_PHI_EXPORT_USER.to_string(),
                "production".to_string(),
                drill_query.clone(),
                1,
                "[\"Service date\",\"Code\",\"Tooth\",\"Fee\",\"Adjustment\",\"Net\"]".to_string(),
                0,
            ),
            (
                OFFICE_SCOPED_PHI_USER.to_string(),
                "production".to_string(),
                drill_query.clone(),
                1,
                "[\"Service date\",\"Code\",\"Tooth\",\"Fee\",\"Adjustment\",\"Net\"]".to_string(),
                0,
            ),
            (
                PRACTICE_PHI_USER.to_string(),
                "production".to_string(),
                drill_query,
                1,
                "[\"Patient\",\"Service date\",\"Code\",\"Tooth\",\"Fee\",\"Adjustment\",\"Net\"]"
                    .to_string(),
                1,
            ),
            (
                PRACTICE_PHI_USER.to_string(),
                "production".to_string(),
                summary_query,
                1,
                "[\"Provider\",\"Gross\",\"Adjustments\",\"Net\"]".to_string(),
                0,
            ),
        ]
    );
}

#[test]
fn report_export_stores_canonical_query_for_named_period_filters_and_empty_default() {
    let books = export_books();
    let security_and_prod = user_with_permissions(
        &books,
        AUDIT_VIEWER,
        "Auditor Producer",
        "auditor-producer-role",
        &[Permission::ReportProduction, Permission::SecurityAuditView],
        None,
    );

    catalog::export_report(
        &books.db,
        &security_and_prod,
        "production",
        &ReportRequest {
            period: Some(PeriodName::LastMonth),
            office_id: Some(NORTH.to_string()),
            group_by: Some("month".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    catalog::export_report(
        &books.db,
        &security_and_prod,
        "no_shows",
        &ReportRequest {
            from: Some(date(OCTOBER_START)),
            to: Some(date(OCTOBER_END)),
            provider_id: Some(GRACE.to_string()),
            weekday: Some("mon".to_string()),
            patient_id: Some(books.patient_id.clone()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    catalog::export_report(
        &books.db,
        &security_and_prod,
        "exports",
        &ReportRequest::default(),
    )
    .unwrap();

    let queries: Vec<(String, String)> = books
        .db
        .conn()
        .prepare("SELECT report, query FROM report_export ORDER BY position")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        queries,
        vec![
            (
                "production".to_string(),
                format!("period=last_month&office_id={NORTH}&group_by=month"),
            ),
            (
                "no_shows".to_string(),
                format!(
                    "from={OCTOBER_START}&to={OCTOBER_END}&provider_id={GRACE}&weekday=mon&patient_id={}",
                    books.patient_id
                ),
            ),
            ("exports".to_string(), String::new()),
        ]
    );
}

#[test]
fn export_report_rolls_back_both_audit_rows_atomically_if_either_insert_fails() {
    let books = export_books();
    post_crown(&books, "crown-atomic", &books.chart_id, "2026-10-10");
    let before_audit = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let before_export = count(&books.db, "SELECT COUNT(*) FROM report_export");

    books
        .db
        .conn()
        .execute_batch(
            "CREATE TRIGGER fail_report_export BEFORE INSERT ON report_export \
             BEGIN SELECT RAISE(ABORT, 'report export unavailable'); END;",
        )
        .unwrap();
    let failed = catalog::export_report(&books.db, &READER, "production", &october());
    assert!(failed.is_err());
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_audit
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM report_export"),
        before_export
    );

    books
        .db
        .conn()
        .execute_batch(
            "DROP TRIGGER fail_report_export; \
             CREATE TRIGGER fail_audit_export BEFORE INSERT ON audit_event \
             WHEN NEW.action = 'export_report' \
             BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END;",
        )
        .unwrap();
    let failed_audit = catalog::export_report(&books.db, &READER, "production", &october());
    assert!(failed_audit.is_err());
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_audit
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM report_export"),
        before_export
    );
}

#[test]
fn hidden_and_unknown_exports_return_not_found_and_write_no_report_export_row() {
    let books = export_books();
    let financial_only = user_with_permissions(
        &books,
        LIMITED_USER,
        "Financial Reader",
        "financial-only-role",
        &[Permission::ReportFinancial],
        None,
    );
    let before_audit = count(&books.db, "SELECT COUNT(*) FROM audit_event");

    let unknown = catalog::export_report(&books.db, &financial_only, "nonesuch", &october());
    assert!(matches!(unknown, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_audit
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM report_export"), 0);

    let hidden = catalog::export_report(&books.db, &financial_only, "production", &october());
    assert!(matches!(hidden, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_audit + 1
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM report_export"), 0);
    let denied: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "export_report".to_string(),
            "denied".to_string(),
            Some("report.own_production".to_string()),
        )
    );
}

#[test]
fn exports_report_lists_newest_first_in_practice_time_and_flags_over_limit_boundary() {
    let books = export_books();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "UPDATE practice SET export_alert_rows = 3 WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    let security = user_with_permissions(
        &books,
        AUDIT_VIEWER,
        "Security Officer",
        "security-viewer-role",
        &[Permission::SecurityAuditView],
        None,
    );
    insert_user(&books.db, NO_PHI_EXPORT_USER, "Alex Exporter");

    insert_raw_export(
        &books,
        &RawExport {
            id: "01JA000000000000000000Z999",
            position: 1,
            occurred_at: "2026-10-12T04:40:00.000Z",
            user_id: NO_PHI_EXPORT_USER,
            report: "reactivation",
            query: "",
            row_count: 2,
            columns: "[\"Patient\",\"Last visit\"]",
            phi: 1,
        },
    )
    .unwrap();
    insert_raw_export(
        &books,
        &RawExport {
            id: "01JA000000000000000000Z888",
            position: 2,
            occurred_at: "2026-10-12T04:45:00.000Z",
            user_id: NO_PHI_EXPORT_USER,
            report: "production",
            query: "period=this_month",
            row_count: 5,
            columns: "[\"Provider\",\"Gross\",\"Adjustments\",\"Net\"]",
            phi: 0,
        },
    )
    .unwrap();
    insert_raw_export(
        &books,
        &RawExport {
            id: "01JA000000000000000000Z777",
            position: 3,
            occurred_at: "2026-10-12T04:50:00.000Z",
            user_id: NO_PHI_EXPORT_USER,
            report: "reactivation",
            query: "",
            row_count: 3,
            columns: "[\"Patient\",\"Last visit\",\"Lifetime production\"]",
            phi: 1,
        },
    )
    .unwrap();
    insert_raw_export(
        &books,
        &RawExport {
            id: "01JA000000000000000000Z666",
            position: 4,
            occurred_at: "2026-10-19T04:40:00.000Z",
            user_id: PRAKARI_ACTOR,
            report: "unscheduled_treatment",
            query: "period=this_month",
            row_count: 1850,
            columns: "[\"Patient\",\"Unscheduled value\",\"Date accepted\"]",
            phi: 1,
        },
    )
    .unwrap();

    let report = catalog::run_report(
        &books.db,
        &security,
        "exports",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(report.name, "exports");
    assert_eq!(report.title, "Exports");
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert_eq!(report.totals, None);
    let cols: Vec<(&str, &str, ColumnKind, bool)> = report
        .columns
        .iter()
        .map(|col| (col.key.as_str(), col.label.as_str(), col.kind, col.phi))
        .collect();
    assert_eq!(
        cols,
        vec![
            ("when", "When", ColumnKind::Text, false),
            ("user", "User", ColumnKind::Text, false),
            ("report", "Report", ColumnKind::Text, false),
            ("rows", "Rows", ColumnKind::Count, false),
            ("fields", "Fields", ColumnKind::Text, false),
            ("phi", "PHI", ColumnKind::Text, false),
            ("over_limit", "Over limit", ColumnKind::Text, false),
        ]
    );
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![
            "01JA000000000000000000Z666",
            "01JA000000000000000000Z777",
            "01JA000000000000000000Z888",
            "01JA000000000000000000Z999",
        ]
    );
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("2026-10-18 22:40:00".to_string()),
            Cell::Text("Front Desk".to_string()),
            Cell::Text("unscheduled_treatment".to_string()),
            Cell::Number(1850),
            Cell::Text("Patient, Unscheduled value, Date accepted".to_string()),
            Cell::Text("Yes".to_string()),
            Cell::Text("Yes".to_string()),
        ]
    );
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("2026-10-11 22:50:00".to_string()),
            Cell::Text("Alex Exporter".to_string()),
            Cell::Text("reactivation".to_string()),
            Cell::Number(3),
            Cell::Text("Patient, Last visit, Lifetime production".to_string()),
            Cell::Text("Yes".to_string()),
            Cell::Text("Yes".to_string()),
        ]
    );
    assert_eq!(
        report.rows[2].cells,
        vec![
            Cell::Text("2026-10-11 22:45:00".to_string()),
            Cell::Text("Alex Exporter".to_string()),
            Cell::Text("production".to_string()),
            Cell::Number(5),
            Cell::Text("Provider, Gross, Adjustments, Net".to_string()),
            Cell::Text("No".to_string()),
            Cell::Text("No".to_string()),
        ]
    );
    assert_eq!(
        report.rows[3].cells,
        vec![
            Cell::Text("2026-10-11 22:40:00".to_string()),
            Cell::Text("Alex Exporter".to_string()),
            Cell::Text("reactivation".to_string()),
            Cell::Number(2),
            Cell::Text("Patient, Last visit".to_string()),
            Cell::Text("Yes".to_string()),
            Cell::Text("No".to_string()),
        ]
    );

    let filtered = catalog::run_report(
        &books.db,
        &security,
        "exports",
        &ReportRequest {
            from: Some(date("2026-10-18")),
            to: Some(date("2026-10-18")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].key, "01JA000000000000000000Z666");

    let csv_no_period =
        catalog::export_report(&books.db, &security, "exports", &ReportRequest::default()).unwrap();
    assert_eq!(csv_no_period.filename, "exports.csv");
    assert_eq!(csv_no_period.row_count, 4);
    assert!(!csv_no_period.phi);
}

#[test]
fn exports_report_is_hidden_without_security_audit_view_and_refuses_drill_and_filters() {
    let books = export_books();
    let financial = user_with_permissions(
        &books,
        LIMITED_USER,
        "Financial Reader",
        "fin-role",
        &[Permission::ReportFinancial],
        None,
    );
    let security = user_with_permissions(
        &books,
        AUDIT_VIEWER,
        "Security Officer",
        "sec-role",
        &[Permission::SecurityAuditView],
        None,
    );

    assert!(
        !catalog::index(&books.db, &financial)
            .unwrap()
            .iter()
            .any(|def| def.name == "exports")
    );
    let indexed = catalog::index(&books.db, &security).unwrap();
    let entry = indexed.iter().find(|def| def.name == "exports").unwrap();
    assert_eq!(entry.key, 'x');
    assert_eq!(entry.group.name(), "security");
    assert_eq!(entry.permission, Permission::SecurityAuditView);
    assert!(REPORTS.iter().any(|def| def.name == "exports"));

    let hidden = catalog::run_report(&books.db, &financial, "exports", &ReportRequest::default());
    assert!(matches!(hidden, Err(ReportError::NotFound)));

    let bad_drill = catalog::run_report(
        &books.db,
        &security,
        "exports",
        &ReportRequest {
            drill: Some("any".to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(bad_drill, Err(ReportError::Invalid("drill"))));

    let bad_filter = catalog::run_report(
        &books.db,
        &security,
        "exports",
        &ReportRequest {
            period: Some(PeriodName::ThisMonth),
            user_id: Some(AUDIT_VIEWER.to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(bad_filter, Err(ReportError::Invalid("user_id"))));
}
