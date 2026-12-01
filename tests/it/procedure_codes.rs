use crate::common::*;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::plans::{self, PlanItemWarning, PlanTarget, PlanVersion, PlanWarning, PlannedItem};
use prakari::procedure_codes::{
    self, EditionDiff, EditionError, EditionImport, EditionRow, ProcedureCodeLabel,
};

const NO_REPLACEMENTS: &[&str] = &[];

fn active<'a>(code: &'a str, description: &'a str) -> EditionRow<'a> {
    EditionRow {
        code,
        description,
        is_deleted: false,
        replacement_codes: NO_REPLACEMENTS,
    }
}

fn deleted<'a>(
    code: &'a str,
    description: &'a str,
    replacement_codes: &'a [&'a str],
) -> EditionRow<'a> {
    EditionRow {
        code,
        description,
        is_deleted: true,
        replacement_codes,
    }
}

fn edition<'a>(year: i32, rows: &'a [EditionRow<'a>]) -> EditionImport<'a> {
    EditionImport {
        practice_id: PRAKARI_PRACTICE,
        edition: year,
        rows,
    }
}

fn confirm(db: &Db, year: i32, rows: &[EditionRow]) {
    try_confirm(db, year, rows).unwrap();
}

fn try_confirm(db: &Db, year: i32, rows: &[EditionRow]) -> Result<(), CommandError> {
    let key = format!("edition-{year}");
    procedure_codes::confirm_edition(db, &request(&key, &key), &edition(year, rows))
}

fn code_id(db: &Db, code: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
            [PRAKARI_PRACTICE, code],
            |row| row.get(0),
        )
        .unwrap()
}

fn description_on(db: &Db, code: &str, on: &str) -> Option<String> {
    procedure_codes::revision_as_of(db, &code_id(db, code), date(on))
        .unwrap()
        .map(|revision| revision.description)
}

fn retired_on(db: &Db, code: &str, on: &str) -> bool {
    procedure_codes::revision_as_of(db, &code_id(db, code), date(on))
        .unwrap()
        .is_some_and(|revision| revision.is_retired)
}

fn codes(list: &[&str]) -> Vec<String> {
    list.iter().map(|code| code.to_string()).collect()
}

fn row_counts(db: &Db) -> Vec<(String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let rows = count(db, &format!("SELECT COUNT(*) FROM \"{name}\""));
            (name, rows)
        })
        .collect()
}

fn revisions_of(db: &Db, code: &str) -> Vec<(i64, String, String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT edition, effective_from, description, is_retired FROM procedurecode_revision \
             WHERE procedure_code_id = ?1 ORDER BY effective_from",
        )
        .unwrap();
    statement
        .query_map([code_id(db, code)], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn plan_one(books: &Books, key: &str, code: &str) -> Vec<PlanItemWarning> {
    let code_id = code_id(&books.db, code);
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[PlannedItem {
                procedure_code_id: &code_id,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .warnings
}

fn label(db: &Db, procedure_id: &str) -> ProcedureCodeLabel {
    procedure_codes::procedure_code_label(db, procedure_id)
        .unwrap()
        .unwrap()
}

#[test]
fn previewing_an_edition_reports_added_changed_and_retired_codes_without_writing() {
    let books = books();
    confirm(
        &books.db,
        2026,
        &[
            active("T1001", "Alpha"),
            active("T1002", "Beta"),
            active("T1003", "Gamma"),
        ],
    );
    let before = row_counts(&books.db);
    let diff = procedure_codes::preview_edition(
        &books.db,
        &edition(
            2027,
            &[
                active("T1001", "Alpha"),
                active("T1002", "Beta revised"),
                deleted("T1003", "Gamma", NO_REPLACEMENTS),
                active("T1004", "Delta"),
            ],
        ),
    )
    .unwrap();
    assert_eq!(
        diff,
        EditionDiff {
            added: codes(&["T1004"]),
            changed: codes(&["T1002"]),
            retired: codes(&["T1003"]),
        }
    );
    assert_eq!(row_counts(&books.db), before);
}

#[test]
fn a_confirmed_edition_takes_effect_on_january_first_of_its_year_and_not_a_day_earlier() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1002", "Beta")]);
    confirm(&books.db, 2027, &[active("T1002", "Beta revised")]);
    assert_eq!(
        description_on(&books.db, "T1002", "2026-12-31").as_deref(),
        Some("Beta")
    );
    assert_eq!(
        description_on(&books.db, "T1002", "2027-01-01").as_deref(),
        Some("Beta revised")
    );
    assert_eq!(
        revisions_of(&books.db, "T1002"),
        [
            (2026, "2026-01-01".to_string(), "Beta".to_string(), 0),
            (
                2027,
                "2027-01-01".to_string(),
                "Beta revised".to_string(),
                0
            ),
        ]
    );
}

#[test]
fn an_edition_imported_in_advance_leaves_todays_description_unchanged() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1002", "Beta")]);
    confirm(&books.db, 2027, &[active("T1002", "Beta revised")]);
    let today = practice_today(&books.db).format("%Y-%m-%d").to_string();
    assert_eq!(
        description_on(&books.db, "T1002", &today).as_deref(),
        Some("Beta")
    );
}

#[test]
fn a_revision_dated_other_than_january_first_of_its_edition_is_rejected_by_the_schema() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1002", "Beta")]);
    let outcome = books.db.conn().execute(
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2027, '2026-12-01', 'Early')",
        [code_id(&books.db, "T1002")],
    );
    assert!(outcome.is_err());
}

#[test]
fn a_code_missing_from_an_import_keeps_its_description_and_is_not_retired() {
    let books = books();
    confirm(
        &books.db,
        2026,
        &[active("T1001", "Alpha"), active("T1002", "Beta")],
    );
    confirm(&books.db, 2027, &[active("T1001", "Alpha revised")]);
    assert_eq!(
        description_on(&books.db, "T1002", "2027-06-01").as_deref(),
        Some("Beta")
    );
    assert!(!retired_on(&books.db, "T1002", "2027-06-01"));
    assert_eq!(
        revisions_of(&books.db, "T1002"),
        [(2026, "2026-01-01".to_string(), "Beta".to_string(), 0)]
    );
}

#[test]
fn a_code_missing_from_an_import_is_absent_from_the_preview() {
    let books = books();
    confirm(
        &books.db,
        2026,
        &[active("T1001", "Alpha"), active("T1002", "Beta")],
    );
    let diff = procedure_codes::preview_edition(
        &books.db,
        &edition(2027, &[active("T1001", "Alpha revised")]),
    )
    .unwrap();
    assert_eq!(
        diff,
        EditionDiff {
            added: Vec::new(),
            changed: codes(&["T1001"]),
            retired: Vec::new(),
        }
    );
}

#[test]
fn an_edition_import_keeps_the_practice_supplied_anatomy_of_a_changed_code() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1002", "Beta")]);
    execute(
        &books.db,
        "UPDATE procedurecode SET treatment_area = 'tooth', chart_effect = 'crown' WHERE id = ?1",
        [code_id(&books.db, "T1002")],
    );
    confirm(&books.db, 2027, &[active("T1002", "Beta revised")]);
    let (area, effect): (Option<String>, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT treatment_area, chart_effect FROM procedurecode WHERE id = ?1",
            [code_id(&books.db, "T1002")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (area.as_deref(), effect.as_deref()),
        (Some("tooth"), Some("crown"))
    );
}

#[test]
fn a_retired_code_number_that_reappears_is_refused_and_the_whole_edition_is_not_written() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2027,
        &[deleted("T1003", "Gamma", NO_REPLACEMENTS)],
    );
    let before = row_counts(&books.db);
    let rows = [active("T1003", "Gamma reused"), active("T1005", "Epsilon")];
    let outcome = try_confirm(&books.db, 2028, &rows);
    assert!(matches!(
        outcome,
        Err(CommandError::Edition(EditionError::RetiredCodeReused { codes: ref reused }))
            if *reused == codes(&["T1003"])
    ));
    let preview = procedure_codes::preview_edition(&books.db, &edition(2028, &rows));
    assert!(matches!(
        preview,
        Err(EditionError::RetiredCodeReused { codes: ref reused }) if *reused == codes(&["T1003"])
    ));
    let after: Vec<(String, i64)> = row_counts(&books.db)
        .into_iter()
        .filter(|(table, _)| table != "audit_event")
        .collect();
    let before: Vec<(String, i64)> = before
        .into_iter()
        .filter(|(table, _)| table != "audit_event")
        .collect();
    assert_eq!(after, before);
    assert!(retired_on(&books.db, "T1003", "2028-06-01"));
}

#[test]
fn a_retired_code_flagged_again_in_a_later_edition_is_not_a_change() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2027,
        &[deleted("T1003", "Gamma", NO_REPLACEMENTS)],
    );
    let diff = procedure_codes::preview_edition(
        &books.db,
        &edition(2028, &[deleted("T1003", "Gamma", NO_REPLACEMENTS)]),
    )
    .unwrap();
    assert_eq!(diff, EditionDiff::default());
}

#[test]
fn retiring_a_code_records_the_replacements_named_in_the_file() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2027,
        &[
            deleted("T1003", "Gamma", &["T1006", "T1007"]),
            active("T1006", "Zeta"),
            active("T1007", "Eta"),
        ],
    );
    let mut expected = vec![code_id(&books.db, "T1006"), code_id(&books.db, "T1007")];
    expected.sort();
    let mut replacements =
        procedure_codes::replacement_code_ids(&books.db, &code_id(&books.db, "T1003")).unwrap();
    replacements.sort();
    assert_eq!(replacements, expected);
    assert!(retired_on(&books.db, "T1003", "2027-01-01"));
    assert!(!retired_on(&books.db, "T1003", "2026-12-31"));
}

#[test]
fn a_replacement_code_unknown_to_the_practice_and_the_file_is_refused() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    let outcome = try_confirm(&books.db, 2027, &[deleted("T1003", "Gamma", &["T1999"])]);
    assert!(matches!(
        outcome,
        Err(CommandError::Edition(EditionError::UnknownReplacementCode { ref code })) if code == "T1999"
    ));
    assert!(!retired_on(&books.db, "T1003", "2027-06-01"));
}

#[test]
fn history_shows_the_description_in_force_on_the_service_date_rather_than_today() {
    let books = books();
    confirm(&books.db, 2025, &[active("T1002", "Beta as of 2025")]);
    confirm(&books.db, 2026, &[active("T1002", "Beta as of 2026")]);
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &code_id(&books.db, "T1002"),
        date("2025-06-01"),
    );
    assert_eq!(
        label(&books.db, &procedure_id),
        ProcedureCodeLabel {
            code: "T1002".to_string(),
            description: Some("Beta as of 2025".to_string()),
            retired_in: None,
        }
    );
}

#[test]
fn history_marks_a_code_retired_as_of_today_with_the_edition_that_retired_it() {
    let books = books();
    confirm(&books.db, 2025, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2026,
        &[deleted("T1003", "Gamma retired wording", NO_REPLACEMENTS)],
    );
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &code_id(&books.db, "T1003"),
        date("2025-03-01"),
    );
    assert_eq!(
        label(&books.db, &procedure_id),
        ProcedureCodeLabel {
            code: "T1003".to_string(),
            description: Some("Gamma".to_string()),
            retired_in: Some(2026),
        }
    );
}

#[test]
fn history_does_not_mark_a_code_retired_only_by_a_future_edition() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2027,
        &[deleted("T1003", "Gamma", NO_REPLACEMENTS)],
    );
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &code_id(&books.db, "T1003"),
        service_date(),
    );
    assert_eq!(label(&books.db, &procedure_id).retired_in, None);
}

#[test]
fn planning_a_retired_code_warns_with_its_replacements_and_still_saves_the_item() {
    let books = books();
    confirm(&books.db, 2025, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2026,
        &[
            deleted("T1003", "Gamma", &["T1006"]),
            active("T1006", "Zeta"),
        ],
    );
    let warnings = plan_one(&books, "plan", "T1003");
    assert_eq!(
        warnings,
        [PlanItemWarning {
            item_index: 0,
            warning: PlanWarning::RetiredCode {
                retired_in: 2026,
                replacement_code_ids: vec![code_id(&books.db, "T1006")],
            },
        }]
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        1
    );
}

#[test]
fn planning_a_retired_code_without_a_mapping_warns_with_no_suggestions() {
    let books = books();
    confirm(&books.db, 2025, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2026,
        &[deleted("T1003", "Gamma", NO_REPLACEMENTS)],
    );
    let warnings = plan_one(&books, "plan", "T1003");
    assert_eq!(
        warnings,
        [PlanItemWarning {
            item_index: 0,
            warning: PlanWarning::RetiredCode {
                retired_in: 2026,
                replacement_code_ids: Vec::new(),
            },
        }]
    );
}

#[test]
fn planning_a_code_retired_only_by_a_future_edition_does_not_warn_yet() {
    let books = books();
    confirm(&books.db, 2026, &[active("T1003", "Gamma")]);
    confirm(
        &books.db,
        2027,
        &[deleted("T1003", "Gamma", NO_REPLACEMENTS)],
    );
    assert_eq!(plan_one(&books, "plan", "T1003"), []);
}

#[test]
fn history_kind_rejects_a_value_outside_the_seven_kinds() {
    let books = books();
    let insert = |id: &str, kind: &str| {
        books.db.conn().execute(
            "INSERT INTO procedurecode (id, practice_id, code, history_kind) \
             VALUES (?1, ?2, ?1, ?3)",
            [id, PRAKARI_PRACTICE, kind],
        )
    };
    for kind in procedure_codes::HistoryKind::ALL {
        assert_eq!(insert(kind.as_str(), kind.as_str()).unwrap(), 1);
    }
    assert!(insert("perio_maintenance", "perio_maintenance").is_err());
}

#[test]
fn history_kinds_are_the_seven_names_in_the_order_the_chip_lists_them() {
    let names: Vec<&str> = procedure_codes::HistoryKind::ALL
        .into_iter()
        .map(procedure_codes::HistoryKind::as_str)
        .collect();
    assert_eq!(
        names,
        [
            "prophy",
            "srp",
            "exam",
            "bitewings",
            "full_mouth",
            "panoramic",
            "periapical"
        ]
    );
    for kind in procedure_codes::HistoryKind::ALL {
        assert_eq!(
            procedure_codes::HistoryKind::parse(kind.as_str()),
            Some(kind)
        );
    }
    assert_eq!(
        procedure_codes::HistoryKind::parse("perio_maintenance"),
        None
    );
}
