use crate::common::*;
use prakari::chart_state::{self, ChartState};
use prakari::clinical::ClinicalError;
use prakari::commands::CommandError;
use prakari::permissions::Permission;

const SET_SHOW_PRIMARY_TEETH: &str = "set_show_primary_teeth";
const UNDO_SHOW_PRIMARY_TEETH: &str = "undo_show_primary_teeth";
const VIEWER: &str = "01JA0000000000000000000196";
const VIEWER_ROLE: &str = "primary-view-only";
const IMPORTED_CHART: &str = "01JA00000000000000000000C2";

fn read_state(books: &Books) -> ChartState {
    chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        building_today(&books.db),
        None,
    )
    .unwrap()
}

fn stored_flag(books: &Books, chart_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT show_primary_teeth FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn command_rows(books: &Books, operation: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = ?1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn command_id(books: &Books, operation: &str, key: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = ?1 AND idempotency_key = ?2",
            [operation, key],
            |row| row.get(0),
        )
        .unwrap()
}

fn set(books: &Books, key: &str, hash: &str, show: bool) -> Result<String, CommandError> {
    chart_state::set_show_primary_teeth(&books.db, &request(key, hash), &books.chart_id, show)
}

#[test]
fn show_primary_teeth_defaults_false() {
    let books = books();
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    let state = read_state(&books);
    assert!(!state.show_primary_teeth);
    assert_eq!(state.birth_date, None);
}

#[test]
fn chart_state_carries_the_patients_birth_date() {
    let books = books();
    execute(
        &books.db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        ["2017-05-02", &books.person_id],
    );
    let state = read_state(&books);
    assert_eq!(state.birth_date, Some(date("2017-05-02")));
    assert!(!state.show_primary_teeth);
}

#[test]
fn set_show_primary_teeth_records_the_value_and_audits_it() {
    let books = books();
    let result = set(&books, "show", "show", true).unwrap();
    assert_eq!(result, format!("{}:0", books.chart_id));
    assert_eq!(stored_flag(&books, &books.chart_id), 1);
    assert!(read_state(&books).show_primary_teeth);
    let audit: (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id FROM audit_event \
             WHERE outcome = 'success' AND action = ?1",
            [SET_SHOW_PRIMARY_TEETH],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            SET_SHOW_PRIMARY_TEETH.to_string(),
            "chart".to_string(),
            books.chart_id.clone(),
            books.patient_id.clone(),
        )
    );
    assert_eq!(command_rows(&books, SET_SHOW_PRIMARY_TEETH), 1);
}

#[test]
fn set_show_primary_teeth_is_idempotent() {
    let books = books();
    let first = set(&books, "once", "once", true).unwrap();
    execute(
        &books.db,
        "UPDATE chart SET show_primary_teeth = 0 WHERE id = ?1",
        [&books.chart_id],
    );
    let second = set(&books, "once", "once", true).unwrap();
    assert_eq!(second, first);
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    assert_eq!(command_rows(&books, SET_SHOW_PRIMARY_TEETH), 1);
    let reused = set(&books, "once", "other", false);
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(command_rows(&books, SET_SHOW_PRIMARY_TEETH), 1);
}

#[test]
fn set_show_primary_teeth_refuses_without_chart_record() {
    let books = books();
    insert_user(&books.db, VIEWER, "Viewer");
    create_role(
        &books.db,
        VIEWER_ROLE,
        "Views charts",
        &[Permission::ChartView],
    );
    assign_role(&books.db, VIEWER, VIEWER_ROLE, None);
    let outcome = chart_state::set_show_primary_teeth(
        &books.db,
        &request_by(VIEWER, "denied", "denied"),
        &books.chart_id,
        true,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    assert_eq!(command_rows(&books, SET_SHOW_PRIMARY_TEETH), 0);
    let denied: (String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT outcome, permission FROM audit_event WHERE user_id = ?1 AND action = ?2",
            [VIEWER, SET_SHOW_PRIMARY_TEETH],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        ("denied".to_string(), Some("chart.record".to_string()))
    );
}

#[test]
fn set_show_primary_teeth_refuses_an_imported_chart() {
    let books = books();
    execute(
        &books.db,
        "INSERT INTO chart (id, patient_id, name, role, document_folder) \
         VALUES (?1, ?2, 'Other practice', 'imported', ?1)",
        [IMPORTED_CHART, &books.patient_id],
    );
    let outcome = chart_state::set_show_primary_teeth(
        &books.db,
        &request("imported", "imported"),
        IMPORTED_CHART,
        true,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::ImportedChartIsReadOnly
        ))
    ));
    assert_eq!(stored_flag(&books, IMPORTED_CHART), 0);
    assert_eq!(command_rows(&books, SET_SHOW_PRIMARY_TEETH), 0);
}

#[test]
fn undo_show_primary_teeth_restores_the_previous_value() {
    let books = books();
    set(&books, "show", "show", true).unwrap();
    let shown = command_id(&books, SET_SHOW_PRIMARY_TEETH, "show");
    let restored =
        chart_state::undo_show_primary_teeth(&books.db, &request("undo-show", "undo-show"), &shown)
            .unwrap();
    assert_eq!(restored, format!("{}:1", books.chart_id));
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    assert!(!read_state(&books).show_primary_teeth);

    set(&books, "show-again", "show-again", true).unwrap();
    set(&books, "hide", "hide", false).unwrap();
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    let hidden = command_id(&books, SET_SHOW_PRIMARY_TEETH, "hide");
    chart_state::undo_show_primary_teeth(&books.db, &request("undo-hide", "undo-hide"), &hidden)
        .unwrap();
    assert_eq!(stored_flag(&books, &books.chart_id), 1);
    execute(
        &books.db,
        "UPDATE chart SET show_primary_teeth = 0 WHERE id = ?1",
        [&books.chart_id],
    );
    let replay = chart_state::undo_show_primary_teeth(
        &books.db,
        &request("undo-hide", "undo-hide"),
        &hidden,
    )
    .unwrap();
    assert_eq!(replay, format!("{}:0", books.chart_id));
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    assert_eq!(command_rows(&books, UNDO_SHOW_PRIMARY_TEETH), 2);
}

#[test]
fn undo_show_primary_teeth_refuses_a_command_that_did_not_set_the_flag() {
    let books = books();
    let outcome = chart_state::undo_show_primary_teeth(
        &books.db,
        &request("missing", "missing"),
        "01JA00000000000000000000FE",
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::UnknownShowPrimaryCommand
        ))
    ));
    assert_eq!(stored_flag(&books, &books.chart_id), 0);
    assert_eq!(command_rows(&books, UNDO_SHOW_PRIMARY_TEETH), 0);
}
