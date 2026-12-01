use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::commands::{CommandError, Reader};
use prakari::db::{Clock, Db};
use prakari::notes;
use prakari::patients::{self, PersonDetails, PersonError};
use prakari::perio;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, Definition, Report, ReportError, ReportRequest,
};

const ADA: &str = "01JA0000000000000000000A11";
const BEA: &str = "01JA0000000000000000000B22";
const CARA: &str = "01JA0000000000000000000C33";
const AUDITOR: &str = "01JA0000000000000000000D44";
const UNKNOWN_PATIENT: &str = "01JA0000000000000000000999";
const VALUES_TEXT: &str =
    "Before and After read Withheld for a reader who may not read the patient's record.";
const WHEN_TEXT: &str = "Practice-local time. A day-book or search view of the same patient by the same user is listed once per day.";

fn reader(user_id: &'static str) -> Reader<'static> {
    Reader { user_id }
}

fn at(books: &mut Books, year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) {
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, minute, second)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn hire_reader(db: &Db, id: &str, name: &str, role_id: &str, permissions: &[Permission]) {
    insert_user(db, id, name);
    create_role(db, role_id, name, permissions);
    assign_role(db, id, role_id, None);
}

fn hire_trail_users(db: &Db) {
    hire_reader(db, ADA, "Ada North", "role-ada", &[Permission::PatientView]);
    hire_reader(db, BEA, "Bea South", "role-bea", &[Permission::PatientEdit]);
    insert_user_with_template(db, CARA, "Cara Ledger", "bil");
}

fn hire_auditor(db: &Db) {
    hire_reader(
        db,
        AUDITOR,
        "Dina Audit",
        "role-audit",
        &[Permission::SecurityAuditView],
    );
}

fn newest_audit_id(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn read_patient(books: &mut Books, user_id: &'static str, patient_id: &str) -> String {
    let found = patients::patient_by_id(&books.db, &reader(user_id), patient_id).unwrap();
    assert!(found.is_some());
    newest_audit_id(&books.db)
}

fn edit_preferred_name(books: &Books, patient_id: &str) -> String {
    patients::set_person_details(
        &books.db,
        &request_by(BEA, "preferred-name", "hash"),
        &PersonDetails {
            patient_id,
            preferred_name: Some("Lindy"),
            sex: None,
            language: None,
            interpreter_needed: false,
        },
    )
    .unwrap();
    newest_audit_id(&books.db)
}

fn fail_language(books: &Books, patient_id: &str) -> String {
    let outcome = patients::set_person_details(
        &books.db,
        &request_by(BEA, "bad-language", "hash"),
        &PersonDetails {
            patient_id,
            preferred_name: None,
            sex: None,
            language: Some("e1g"),
            interpreter_needed: false,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Person(PersonError::LanguageCodeInvalid))
    ));
    newest_audit_id(&books.db)
}

fn deny_notes(books: &Books, chart_id: &str) -> String {
    let outcome = notes::chart_notes(&books.db, &reader(CARA), chart_id);
    match outcome {
        Err(CommandError::Forbidden { permission }) => {
            assert_eq!(permission, Permission::NoteView);
        }
        other => panic!("expected a note.view denial, got {other:?}"),
    }
    newest_audit_id(&books.db)
}

fn between(patient_id: Option<&str>, user_id: Option<&str>, from: &str, to: &str) -> ReportRequest {
    ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        office_id: Some(PRAKARI_OFFICE.to_string()),
        patient_id: patient_id.map(str::to_string),
        user_id: user_id.map(str::to_string),
        ..ReportRequest::default()
    }
}

fn run(db: &Db, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(db, reader, "patient_audit", request)
}

fn text_column(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi: false,
    }
}

fn trail_row(
    key: &str,
    when: &str,
    user: &str,
    action: &str,
    record: &str,
    outcome: &str,
    permission: Cell,
) -> prakari::reports::model::Row {
    prakari::reports::model::Row {
        key: key.to_string(),
        cells: vec![
            Cell::Text(when.to_string()),
            Cell::Text(user.to_string()),
            Cell::Text(action.to_string()),
            Cell::Text(record.to_string()),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Text(outcome.to_string()),
            permission,
        ],
        drill: None,
        patient_id: None,
    }
}

fn withheld_values_row(key: &str, when: &str, user: &str) -> prakari::reports::model::Row {
    let mut row = trail_row(
        key,
        when,
        user,
        "set_person_details",
        "person",
        "success",
        Cell::Empty,
    );
    row.cells[4] = Cell::Text("Preferred name".to_string());
    row.cells[6] = Cell::Text("Withheld".to_string());
    row
}

fn assert_envelope(
    report: &Report,
    patient_id: &str,
    patient_label: &str,
    from: NaiveDate,
    to: NaiveDate,
) {
    assert_eq!(report.name, "patient_audit");
    assert_eq!(report.title, "Patient audit trail");
    assert_eq!(report.office_id, None);
    assert_eq!(report.totals, None);
    assert_eq!(report.totals_drill, None);
    assert!(!report.drilled);
    assert_eq!(
        report
            .period
            .as_ref()
            .map(|period| (period.from, period.to)),
        Some((from, to))
    );
    assert_eq!(
        report.filters,
        vec![AppliedFilter {
            name: "patient_id".to_string(),
            value: patient_id.to_string(),
            label: patient_label.to_string(),
        }]
    );
    assert_eq!(
        report.columns,
        vec![
            text_column("when", "When"),
            text_column("user", "User"),
            text_column("action", "Action"),
            text_column("record", "Record"),
            text_column("field", "Field"),
            phi_column("before", "Before"),
            phi_column("after", "After"),
            text_column("outcome", "Outcome"),
            text_column("permission", "Missing permission"),
        ]
    );
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: "When".to_string(),
                text: WHEN_TEXT.to_string(),
            },
            Definition {
                term: "Before and After".to_string(),
                text: VALUES_TEXT.to_string(),
            }
        ]
    );
}

fn phi_column(key: &str, label: &str) -> Column {
    Column {
        phi: true,
        ..text_column(key, label)
    }
}

struct Trail {
    books: Books,
    lina: String,
    failure: String,
    denial: String,
    edit: String,
    read: String,
    other: String,
}

fn recorded_trail() -> Trail {
    let mut books = books();
    hire_trail_users(&books.db);
    hire_auditor(&books.db);
    let (lina, _) = new_patient(&books.db, "lina", "Lina", "Moss");
    let (otto, _) = new_patient(&books.db, "otto", "Otto", "Birch");
    let chart_id = office_chart(&books.db, &lina);
    at(&mut books, 2026, 10, 31, 18, 0, 0);
    let read = read_patient(&mut books, ADA, &lina);
    at(&mut books, 2026, 11, 1, 5, 30, 0);
    let edit = edit_preferred_name(&books, &lina);
    at(&mut books, 2026, 10, 30, 7, 0, 0);
    let denial = deny_notes(&books, &chart_id);
    at(&mut books, 2026, 10, 31, 20, 0, 0);
    let failure = fail_language(&books, &lina);
    at(&mut books, 2026, 10, 15, 16, 45, 0);
    let other = read_patient(&mut books, ADA, &otto);
    at(&mut books, 2026, 11, 15, 18, 0, 0);
    Trail {
        books,
        lina,
        failure,
        denial,
        edit,
        read,
        other,
    }
}

#[test]
fn the_trail_lists_each_event_of_the_patient_with_user_local_time_action_and_outcome_newest_first()
{
    let trail = recorded_trail();
    let generated_at = trail.books.db.now_utc();
    let report = run(
        &trail.books.db,
        &reader(AUDITOR),
        &between(Some(&trail.lina), None, "2026-10-01", "2026-10-31"),
    )
    .unwrap();
    assert_eq!(report.generated_at, generated_at);
    assert_envelope(
        &report,
        &trail.lina,
        "Moss, Lina",
        date("2026-10-01"),
        date("2026-10-31"),
    );
    assert_eq!(
        report.rows,
        vec![
            trail_row(
                &trail.failure,
                "2026-10-31 14:00:00",
                "Bea South",
                "set_person_details",
                "command",
                "failed",
                Cell::Empty,
            ),
            trail_row(
                &trail.denial,
                "2026-10-30 01:00:00",
                "Cara Ledger",
                "chart_notes",
                "chart",
                "denied",
                Cell::Text("note.view".to_string()),
            ),
            withheld_values_row(
                &format!("{}.1", trail.edit),
                "2026-10-31 23:30:00",
                "Bea South",
            ),
            trail_row(
                &trail.read,
                "2026-10-31 12:00:00",
                "Ada North",
                "patient_by_id",
                "patient",
                "success",
                Cell::Empty,
            ),
        ]
    );
    assert!(report.rows.iter().all(|row| row.key != trail.other));
}

#[test]
fn a_denied_view_is_listed_with_the_permission_it_lacked() {
    let trail = recorded_trail();
    let report = run(
        &trail.books.db,
        &reader(AUDITOR),
        &between(Some(&trail.lina), None, "2026-10-01", "2026-10-31"),
    )
    .unwrap();
    let denied = report
        .rows
        .iter()
        .find(|row| row.key == trail.denial)
        .unwrap();
    assert_eq!(denied.cells[2], Cell::Text("chart_notes".to_string()));
    assert_eq!(denied.cells[7], Cell::Text("denied".to_string()));
    assert_eq!(denied.cells[8], Cell::Text("note.view".to_string()));
    let read = report
        .rows
        .iter()
        .find(|row| row.key == trail.read)
        .unwrap();
    assert_eq!(read.cells[2], Cell::Text("patient_by_id".to_string()));
    assert_eq!(read.cells[7], Cell::Text("success".to_string()));
    assert_eq!(read.cells[8], Cell::Empty);
    let edit_key = format!("{}.1", trail.edit);
    let edit = report.rows.iter().find(|row| row.key == edit_key).unwrap();
    assert_eq!(edit.cells[2], Cell::Text("set_person_details".to_string()));
    assert_eq!(edit.cells[7], Cell::Text("success".to_string()));
    assert_eq!(edit.cells[8], Cell::Empty);
}

#[test]
fn an_event_late_on_the_last_local_day_of_a_month_belongs_to_that_month() {
    let mut books = books();
    hire_reader(
        &books.db,
        ADA,
        "Ada North",
        "role-ada",
        &[Permission::PatientView],
    );
    hire_auditor(&books.db);
    at(&mut books, 2026, 9, 15, 18, 0, 0);
    let (lina, _) = new_patient(&books.db, "lina", "Lina", "Moss");
    at(&mut books, 2026, 11, 1, 5, 30, 0);
    let event = read_patient(&mut books, ADA, &lina);
    let october = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), None, "2026-10-01", "2026-10-31"),
    )
    .unwrap();
    assert_eq!(
        october.rows,
        vec![trail_row(
            &event,
            "2026-10-31 23:30:00",
            "Ada North",
            "patient_by_id",
            "patient",
            "success",
            Cell::Empty,
        )]
    );
    let november = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), None, "2026-11-01", "2026-11-30"),
    )
    .unwrap();
    assert!(november.rows.iter().all(|row| row.key != event));
}

#[test]
fn the_user_filter_keeps_only_that_users_events() {
    let mut books = books();
    hire_trail_users(&books.db);
    hire_auditor(&books.db);
    let (lina, _) = new_patient(&books.db, "lina", "Lina", "Moss");
    at(&mut books, 2026, 6, 1, 18, 0, 0);
    let ada = read_patient(&mut books, ADA, &lina);
    at(&mut books, 2026, 6, 2, 18, 0, 0);
    let bea = edit_preferred_name(&books, &lina);
    at(&mut books, 2026, 7, 15, 18, 0, 0);
    let both = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), None, "2026-06-01", "2026-06-30"),
    )
    .unwrap();
    assert_eq!(
        both.rows,
        vec![
            withheld_values_row(&format!("{bea}.1"), "2026-06-02 12:00:00", "Bea South"),
            trail_row(
                &ada,
                "2026-06-01 12:00:00",
                "Ada North",
                "patient_by_id",
                "patient",
                "success",
                Cell::Empty,
            ),
        ]
    );
    let only_ada = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), Some(ADA), "2026-06-01", "2026-06-30"),
    )
    .unwrap();
    assert_eq!(
        only_ada.rows,
        vec![trail_row(
            &ada,
            "2026-06-01 12:00:00",
            "Ada North",
            "patient_by_id",
            "patient",
            "success",
            Cell::Empty,
        )]
    );
    assert_eq!(
        only_ada.filters,
        vec![
            AppliedFilter {
                name: "patient_id".to_string(),
                value: lina.clone(),
                label: "Moss, Lina".to_string(),
            },
            AppliedFilter {
                name: "user_id".to_string(),
                value: ADA.to_string(),
                label: "Ada North".to_string(),
            },
        ]
    );
    let only_bea = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), Some(BEA), "2026-06-01", "2026-06-30"),
    )
    .unwrap();
    assert_eq!(
        only_bea.rows,
        vec![withheld_values_row(
            &format!("{bea}.1"),
            "2026-06-02 12:00:00",
            "Bea South",
        )]
    );
    assert_eq!(only_bea.filters[1].label, "Bea South");
    assert_eq!(only_bea.filters[1].value, BEA);
}

#[test]
fn a_trail_without_a_known_patient_is_refused() {
    let books = books();
    hire_auditor(&books.db);
    let (lina, _) = new_patient(&books.db, "lina", "Lina", "Moss");
    for patient_id in [None, Some(UNKNOWN_PATIENT), Some("nope")] {
        let outcome = run(
            &books.db,
            &reader(AUDITOR),
            &between(patient_id, None, "2026-10-01", "2026-10-31"),
        );
        assert!(
            matches!(outcome, Err(ReportError::Invalid("patient_id"))),
            "{patient_id:?} -> {outcome:?}"
        );
    }
    let known = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), None, "2026-10-01", "2026-10-31"),
    );
    assert!(known.is_ok(), "{known:?}");
}

#[test]
fn a_reader_without_audit_view_is_told_not_found_and_one_denied_row_names_the_permission() {
    let books = books();
    hire_auditor(&books.db);
    let (lina, _) = new_patient(&books.db, "lina", "Lina", "Moss");
    let hidden: Vec<&str> = catalog::index(&books.db, &READER)
        .unwrap()
        .iter()
        .map(|definition| definition.name)
        .collect();
    assert!(hidden.contains(&"production"));
    assert!(!hidden.contains(&"patient_audit"));
    let shown = catalog::index(&books.db, &reader(AUDITOR)).unwrap();
    assert_eq!(
        shown
            .iter()
            .map(|definition| (definition.name, definition.key))
            .collect::<Vec<_>>(),
        vec![("patient_audit", 'a'), ("exports", 'x')]
    );
    let denied = DeniedRow {
        action: "patient_audit".to_string(),
        target_table: "practice".to_string(),
        outcome: "denied".to_string(),
        permission: Some("security.audit_view".to_string()),
        patient_id: None,
    };
    for patient_id in [
        Some(lina.as_str()),
        Some(UNKNOWN_PATIENT),
        Some("nope"),
        None,
    ] {
        let before = audit_denials(&books.db);
        let outcome = run(
            &books.db,
            &READER,
            &between(patient_id, None, "2026-10-01", "2026-10-31"),
        );
        assert!(
            matches!(outcome, Err(ReportError::NotFound)),
            "{patient_id:?} -> {outcome:?}"
        );
        let after = audit_denials(&books.db);
        assert_eq!(&after[..before.len()], before.as_slice());
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(after.last(), Some(&denied));
    }
}

#[derive(Debug, PartialEq, Eq)]
struct DeniedRow {
    action: String,
    target_table: String,
    outcome: String,
    permission: Option<String>,
    patient_id: Option<String>,
}

fn audit_denials(db: &Db) -> Vec<DeniedRow> {
    db.conn()
        .prepare(
            "SELECT action, target_table, outcome, permission, patient_id FROM audit_event \
             WHERE action = 'patient_audit' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok(DeniedRow {
                action: row.get(0)?,
                target_table: row.get(1)?,
                outcome: row.get(2)?,
                permission: row.get(3)?,
                patient_id: row.get(4)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_perio_report_print_is_listed_on_the_patients_trail() {
    let mut books = books();
    hire_reader(
        &books.db,
        ADA,
        "Ada North",
        "role-ada-print",
        &[Permission::ChartView],
    );
    hire_auditor(&books.db);
    let (lina, _) = new_patient(&books.db, "lina-print", "Lina", "Moss");
    let (otto, _) = new_patient(&books.db, "otto-print", "Otto", "Birch");
    let lina_chart = office_chart(&books.db, &lina);
    let _otto_chart = office_chart(&books.db, &otto);

    at(&mut books, 2026, 10, 14, 17, 15, 0);
    perio::print_perio_report(&books.db, &reader(ADA), &lina_chart).unwrap();
    let print_id = newest_audit_id(&books.db);
    at(&mut books, 2026, 11, 1, 18, 0, 0);

    let lina_trail = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&lina), None, "2026-10-01", "2026-10-31"),
    )
    .unwrap();
    let prints: Vec<_> = lina_trail
        .rows
        .iter()
        .filter(|row| row.cells[2] == Cell::Text("print_perio_report".to_string()))
        .collect();
    assert_eq!(prints.len(), 1);
    assert_eq!(
        prints[0],
        &trail_row(
            &print_id,
            "2026-10-14 11:15:00",
            "Ada North",
            "print_perio_report",
            "chart",
            "success",
            Cell::Empty,
        )
    );

    let otto_trail = run(
        &books.db,
        &reader(AUDITOR),
        &between(Some(&otto), None, "2026-10-01", "2026-10-31"),
    )
    .unwrap();
    assert!(
        otto_trail
            .rows
            .iter()
            .all(|row| row.cells[2] != Cell::Text("print_perio_report".to_string()))
    );
}

const CHECK_FAILED: &str = "CHECK constraint failed";
const CHANGE_COMMAND: &str = "01JA0000000000000000000E01";
const CHANGED_AT: &str = "2026-11-24 12:00:00";

fn change_command(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'set_person_details', ?1, 'hash', '', ?3)",
        rusqlite::params![CHANGE_COMMAND, PRAKARI_ACTOR, CHANGED_AT],
    );
}

fn insert_change(
    books: &Books,
    position: i64,
    field: &str,
    prior: Option<&str>,
    new: Option<&str>,
) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "INSERT INTO audit_change (command_id, position, field, prior_value, new_value) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![CHANGE_COMMAND, position, field, prior, new],
    )
}

fn stored_changes(books: &Books) -> Vec<(i64, String, Option<String>, Option<String>)> {
    books
        .db
        .conn()
        .prepare(
            "SELECT position, field, prior_value, new_value FROM audit_change \
             WHERE command_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([CHANGE_COMMAND], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn an_audit_change_cannot_be_updated_or_deleted_and_keeps_its_values() {
    let books = books();
    change_command(&books);
    insert_change(&books, 1, "preferred_name", Some("Lin"), Some("Lindy")).unwrap();
    let expected = vec![(
        1,
        "preferred_name".to_string(),
        Some("Lin".to_string()),
        Some("Lindy".to_string()),
    )];
    let update = books
        .db
        .conn()
        .execute(
            "UPDATE audit_change SET new_value = 'Other' WHERE command_id = ?1",
            [CHANGE_COMMAND],
        )
        .unwrap_err();
    assert!(
        update.to_string().contains("audit event is immutable"),
        "{update}"
    );
    let delete = books
        .db
        .conn()
        .execute(
            "DELETE FROM audit_change WHERE command_id = ?1",
            [CHANGE_COMMAND],
        )
        .unwrap_err();
    assert!(
        delete.to_string().contains("audit event is immutable"),
        "{delete}"
    );
    assert_eq!(stored_changes(&books), expected);
}

#[test]
fn an_audit_change_refuses_equal_values_an_empty_field_and_a_position_below_one() {
    let books = books();
    change_command(&books);
    let refused = [
        insert_change(&books, 1, "language", Some("es"), Some("es")),
        insert_change(&books, 1, "language", None, None),
        insert_change(&books, 1, "", Some("a"), Some("b")),
        insert_change(&books, 0, "language", Some("a"), Some("b")),
    ];
    for outcome in refused {
        let message = outcome.unwrap_err().to_string();
        assert!(message.contains(CHECK_FAILED), "{message}");
    }
    assert_eq!(stored_changes(&books), vec![]);
    insert_change(&books, 1, "language", None, Some("es")).unwrap();
    insert_change(&books, 2, "sex", Some("male"), None).unwrap();
    let duplicate = insert_change(&books, 2, "sex", Some("male"), Some("other"))
        .unwrap_err()
        .to_string();
    assert!(
        duplicate.contains("UNIQUE constraint failed"),
        "{duplicate}"
    );
    let unknown_command = books
        .db
        .conn()
        .execute(
            "INSERT INTO audit_change (command_id, position, field, prior_value, new_value) \
             VALUES ('01JA0000000000000000000E02', 1, 'sex', 'male', 'other')",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(
        unknown_command.contains("FOREIGN KEY constraint failed"),
        "{unknown_command}"
    );
}

#[test]
fn the_export_patient_index_covers_only_exports_that_name_a_patient_and_refuses_an_unknown_one() {
    let books = books();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('report_export_patient') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(columns, vec!["patient_id".to_string()]);
    let (table, sql): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT tbl_name, sql FROM sqlite_schema WHERE type = 'index' AND name = 'report_export_patient'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(table, "report_export");
    assert!(sql.ends_with("WHERE patient_id IS NOT NULL"), "{sql}");
    let unknown = books
        .db
        .conn()
        .execute(
            "INSERT INTO report_export (id, position, occurred_at, user_id, report, query, row_count, columns, phi, patient_id) \
             VALUES ('01JA0000000000000000000E03', 1, ?1, ?2, 'patient_audit', '', 0, '[]', 0, ?3)",
            rusqlite::params![CHANGED_AT, PRAKARI_ACTOR, UNKNOWN_PATIENT],
        )
        .unwrap_err()
        .to_string();
    assert!(
        unknown.contains("FOREIGN KEY constraint failed"),
        "{unknown}"
    );
}
