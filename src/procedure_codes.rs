use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};

const CONFIRM_EDITION: &str = "confirm_edition";
const CHART_PROCEDURE_CODES: &str = "chart_procedure_codes";
const LIST_PROCEDURE_CODES: &str = "list_procedure_codes";
const LIST_REPORT_PROCEDURE_CODES: &str = "list_report_procedure_codes";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const REPORT_PRODUCTION: Access = Access {
    permission: Permission::ReportProduction,
    office_id: None,
};
const SETUP_CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
    office_id: None,
};
const EDITIONS: std::ops::RangeInclusive<i32> = 1..=9999;
const JANUARY: u32 = 1;
const FIRST_DAY: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryKind {
    Prophy,
    Srp,
    Exam,
    Bitewings,
    FullMouth,
    Panoramic,
    Periapical,
}

impl HistoryKind {
    pub const ALL: [HistoryKind; 7] = [
        HistoryKind::Prophy,
        HistoryKind::Srp,
        HistoryKind::Exam,
        HistoryKind::Bitewings,
        HistoryKind::FullMouth,
        HistoryKind::Panoramic,
        HistoryKind::Periapical,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            HistoryKind::Prophy => "prophy",
            HistoryKind::Srp => "srp",
            HistoryKind::Exam => "exam",
            HistoryKind::Bitewings => "bitewings",
            HistoryKind::FullMouth => "full_mouth",
            HistoryKind::Panoramic => "panoramic",
            HistoryKind::Periapical => "periapical",
        }
    }

    pub fn parse(text: &str) -> Option<HistoryKind> {
        HistoryKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRevision {
    pub edition: i32,
    pub effective_from: NaiveDate,
    pub description: String,
    pub is_retired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureCodeLabel {
    pub code: String,
    pub description: Option<String>,
    pub retired_in: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditionRow<'a> {
    pub code: &'a str,
    pub description: &'a str,
    pub is_deleted: bool,
    pub replacement_codes: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditionImport<'a> {
    pub practice_id: &'a str,
    pub edition: i32,
    pub rows: &'a [EditionRow<'a>],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditionDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub retired: Vec<String>,
}

#[derive(Debug)]
pub enum EditionError {
    EditionOutOfRange { edition: i32 },
    RetiredCodeReused { codes: Vec<String> },
    UnknownReplacementCode { code: String },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for EditionError {
    fn from(failure: rusqlite::Error) -> Self {
        EditionError::Database(failure)
    }
}

impl From<EditionError> for CommandError {
    fn from(failure: EditionError) -> Self {
        match failure {
            EditionError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Edition(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Added,
    Changed,
    Retired,
}

enum RowOutcome {
    Unchanged,
    RetiredCodeReappears,
    Revised(Change),
}

struct PlannedRevision<'a> {
    row: &'a EditionRow<'a>,
    procedure_code_id: Option<String>,
    change: Change,
}

struct EditionPlan<'a> {
    effective_from: NaiveDate,
    revisions: Vec<PlannedRevision<'a>>,
}

impl EditionPlan<'_> {
    fn diff(&self) -> EditionDiff {
        let codes = |change: Change| {
            self.revisions
                .iter()
                .filter(|revision| revision.change == change)
                .map(|revision| revision.row.code.to_string())
                .collect()
        };
        EditionDiff {
            added: codes(Change::Added),
            changed: codes(Change::Changed),
            retired: codes(Change::Retired),
        }
    }
}

pub fn revision_as_of(
    db: &Db,
    procedure_code_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<CodeRevision>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT edition, effective_from, description, is_retired FROM procedurecode_revision \
         WHERE procedure_code_id = ?1 AND effective_from <= ?2 \
         ORDER BY effective_from DESC LIMIT 1",
    )?;
    statement
        .query_row(params![procedure_code_id, SqlDate(on)], |row| {
            let effective_from: SqlDate = row.get(1)?;
            Ok(CodeRevision {
                edition: row.get(0)?,
                effective_from: effective_from.0,
                description: row.get(2)?,
                is_retired: row.get(3)?,
            })
        })
        .optional()
}

pub fn retired_in(
    db: &Db,
    procedure_code_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<i32>> {
    Ok(revision_as_of(db, procedure_code_id, on)?
        .filter(|revision| revision.is_retired)
        .map(|revision| revision.edition))
}

pub(crate) fn retired_today(db: &Db, procedure_code_id: &str) -> rusqlite::Result<Option<i32>> {
    let practice_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT practice_id FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| row.get(0),
        )
        .optional()?;
    match practice_id {
        None => Ok(None),
        Some(practice_id) => retired_in(
            db,
            procedure_code_id,
            local_time::practice_today(db, &practice_id)?,
        ),
    }
}

pub fn replacement_code_ids(db: &Db, retired_code_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT replacement.replacement_code_id FROM procedurecode_replacement replacement \
         JOIN procedurecode code ON code.id = replacement.replacement_code_id \
         WHERE replacement.retired_code_id = ?1 ORDER BY code.code",
    )?;
    statement
        .query_map([retired_code_id], |row| row.get(0))?
        .collect()
}

pub fn procedure_code_label(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<ProcedureCodeLabel>> {
    let procedure: Option<(String, String, SqlDate)> = db
        .conn()
        .query_row(
            "SELECT procedure.procedure_code_id, code.code, procedure.service_date \
             FROM procedure JOIN procedurecode code ON code.id = procedure.procedure_code_id \
             WHERE procedure.id = ?1",
            [procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    procedure
        .map(|(procedure_code_id, code, service_date)| {
            Ok(ProcedureCodeLabel {
                code,
                description: revision_as_of(db, &procedure_code_id, service_date.0)?
                    .map(|revision| revision.description),
                retired_in: retired_today(db, &procedure_code_id)?,
            })
        })
        .transpose()
}

pub fn preview_edition(db: &Db, import: &EditionImport) -> Result<EditionDiff, EditionError> {
    Ok(plan_edition(db, import)?.diff())
}

pub fn confirm_edition(
    db: &Db,
    request: &CommandRequest,
    import: &EditionImport,
) -> Result<(), CommandError> {
    let access = Access {
        permission: Permission::SetupCatalog,
        office_id: None,
    };
    commands::run_refusable(
        db,
        CONFIRM_EDITION,
        request,
        access,
        None,
        |db, _command_id| write_edition(db, import),
    )
    .map(|_| ())
}

fn plan_edition<'a>(
    db: &Db,
    import: &'a EditionImport<'a>,
) -> Result<EditionPlan<'a>, EditionError> {
    let effective_from = edition_start(import.edition)?;
    let mut revisions = Vec::new();
    let mut reused = Vec::new();
    for row in import.rows {
        let procedure_code_id = code_id(db, import.practice_id, row.code)?;
        let current = match &procedure_code_id {
            Some(id) => revision_as_of(db, id, effective_from)?,
            None => None,
        };
        match outcome(row, current.as_ref()) {
            RowOutcome::Unchanged => {}
            RowOutcome::RetiredCodeReappears => reused.push(row.code.to_string()),
            RowOutcome::Revised(change) => revisions.push(PlannedRevision {
                row,
                procedure_code_id,
                change,
            }),
        }
    }
    if !reused.is_empty() {
        return Err(EditionError::RetiredCodeReused { codes: reused });
    }
    require_known_replacements(db, import)?;
    Ok(EditionPlan {
        effective_from,
        revisions,
    })
}

fn edition_start(edition: i32) -> Result<NaiveDate, EditionError> {
    NaiveDate::from_ymd_opt(edition, JANUARY, FIRST_DAY)
        .filter(|_| EDITIONS.contains(&edition))
        .ok_or(EditionError::EditionOutOfRange { edition })
}

fn outcome(row: &EditionRow, current: Option<&CodeRevision>) -> RowOutcome {
    match current {
        Some(current) if current.is_retired && row.is_deleted => RowOutcome::Unchanged,
        Some(current) if current.is_retired => RowOutcome::RetiredCodeReappears,
        _ if row.is_deleted => RowOutcome::Revised(Change::Retired),
        None => RowOutcome::Revised(Change::Added),
        Some(current) if current.description == row.description => RowOutcome::Unchanged,
        Some(_) => RowOutcome::Revised(Change::Changed),
    }
}

fn require_known_replacements(db: &Db, import: &EditionImport) -> Result<(), EditionError> {
    let named = import
        .rows
        .iter()
        .filter(|row| row.is_deleted)
        .flat_map(|row| row.replacement_codes.iter());
    for code in named {
        let in_file = import.rows.iter().any(|row| row.code == *code);
        if !in_file && code_id(db, import.practice_id, code)?.is_none() {
            return Err(EditionError::UnknownReplacementCode {
                code: code.to_string(),
            });
        }
    }
    Ok(())
}

fn write_edition(db: &Db, import: &EditionImport) -> Result<String, EditionError> {
    let plan = plan_edition(db, import)?;
    for revision in &plan.revisions {
        let procedure_code_id = match &revision.procedure_code_id {
            Some(id) => id.clone(),
            None => insert_code(db, import.practice_id, revision.row.code)?,
        };
        write_revision(
            db,
            &procedure_code_id,
            import.edition,
            plan.effective_from,
            revision,
        )?;
    }
    for row in import.rows.iter().filter(|row| row.is_deleted) {
        write_replacements(db, import.practice_id, row)?;
    }
    Ok(import.edition.to_string())
}

fn write_revision(
    db: &Db,
    procedure_code_id: &str,
    edition: i32,
    effective_from: NaiveDate,
    revision: &PlannedRevision,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (procedure_code_id, effective_from) \
         DO UPDATE SET description = excluded.description, is_retired = excluded.is_retired",
        params![
            procedure_code_id,
            edition,
            SqlDate(effective_from),
            revision.row.description,
            revision.change == Change::Retired,
        ],
    )?;
    Ok(())
}

fn write_replacements(db: &Db, practice_id: &str, row: &EditionRow) -> rusqlite::Result<()> {
    for code in row.replacement_codes {
        db.conn().execute(
            "INSERT OR IGNORE INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
             SELECT retired.id, replacement.id FROM procedurecode retired, procedurecode replacement \
             WHERE retired.practice_id = ?1 AND retired.code = ?2 \
               AND replacement.practice_id = ?1 AND replacement.code = ?3",
            params![practice_id, row.code, code],
        )?;
    }
    Ok(())
}

fn insert_code(db: &Db, practice_id: &str, code: &str) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
        params![id, practice_id, code],
    )?;
    Ok(id)
}

pub fn code_id(db: &Db, practice_id: &str, code: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = ?2",
            [practice_id, code],
            |row| row.get(0),
        )
        .optional()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureCodeRow {
    pub id: String,
    pub code: String,
    pub label: String,
    pub treatment_area: Option<String>,
    pub surface_count: Option<i64>,
    pub chart_effect: Option<String>,
    pub first_effective_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureCodeCatalog {
    pub code_edition: String,
    pub codes: Vec<ProcedureCodeRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureCodeSummary {
    pub id: String,
    pub code: String,
    pub label: String,
}

pub fn list_procedure_codes(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<ProcedureCodeSummary>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_PROCEDURE_CODES,
        SETUP_CATALOG,
        ReadTarget::Query,
        load_practice_codes,
    )
}

pub fn list_report_procedure_codes(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<ProcedureCodeSummary>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        LIST_REPORT_PROCEDURE_CODES,
        REPORT_PRODUCTION,
        ReadTarget::Query,
    )?;
    load_practice_codes(db)
}

fn load_practice_codes(db: &Db) -> Result<Vec<ProcedureCodeSummary>, CommandError> {
    let practice_id = local_time::the_practice_id(db)?;
    let today = local_time::practice_today(db, &practice_id)?;
    let mut statement = db.conn().prepare(&format!(
        "SELECT procedurecode.id, procedurecode.code, {DESCRIPTION_IN_FORCE} \
         FROM procedurecode \
         WHERE procedurecode.practice_id = ?1 \
         ORDER BY procedurecode.code, procedurecode.id",
    ))?;
    let codes = statement
        .query_map(params![practice_id, SqlDate(today)], |row| {
            Ok(ProcedureCodeSummary {
                id: row.get(0)?,
                code: row.get(1)?,
                label: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(codes)
}

pub fn chart_procedure_codes(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<ProcedureCodeCatalog, CommandError> {
    commands::read(
        db,
        reader,
        CHART_PROCEDURE_CODES,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| load_catalog(db, chart_id),
    )
}

pub fn edition_in_force(
    db: &Db,
    practice_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<i64>> {
    db.conn().query_row(
        "SELECT MAX(revision.edition) FROM procedurecode_revision revision \
         JOIN procedurecode ON procedurecode.id = revision.procedure_code_id \
         WHERE procedurecode.practice_id = ?1 \
           AND revision.effective_from <= ?2",
        params![practice_id, SqlDate(on)],
        |row| row.get(0),
    )
}

const DESCRIPTION_IN_FORCE: &str = "COALESCE((SELECT revision.description \
     FROM procedurecode_revision revision \
     WHERE revision.procedure_code_id = procedurecode.id AND revision.effective_from <= ?2 \
     ORDER BY revision.effective_from DESC LIMIT 1), procedurecode.code)";

pub(crate) fn description_on(
    db: &Db,
    procedure_code_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<String> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT {DESCRIPTION_IN_FORCE} FROM procedurecode WHERE procedurecode.id = ?1"
    ))?;
    statement.query_row(params![procedure_code_id, SqlDate(on)], |row| row.get(0))
}

fn load_catalog(db: &Db, chart_id: &str) -> Result<ProcedureCodeCatalog, ClinicalError> {
    let (practice_id, home_office_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT patient.practice_id, patient.home_office_id FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
            [chart_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    let today = local_time::local_today(db, &home_office_id)?;
    let edition = edition_in_force(db, &practice_id, today)?;
    let mut statement = db.conn().prepare(&format!(
        "SELECT procedurecode.id, procedurecode.code, procedurecode.treatment_area, \
                procedurecode.surface_count, procedurecode.chart_effect, \
                {DESCRIPTION_IN_FORCE}, \
                (SELECT MIN(revision.effective_from) FROM procedurecode_revision revision \
                 WHERE revision.procedure_code_id = procedurecode.id) \
         FROM procedurecode \
         WHERE procedurecode.practice_id = ?1 \
         ORDER BY procedurecode.code, procedurecode.id",
    ))?;
    let codes = statement
        .query_map(params![practice_id, SqlDate(today)], |row| {
            Ok(ProcedureCodeRow {
                id: row.get(0)?,
                code: row.get(1)?,
                treatment_area: row.get(2)?,
                surface_count: row.get(3)?,
                chart_effect: row.get(4)?,
                label: row.get(5)?,
                first_effective_from: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ProcedureCodeCatalog {
        code_edition: edition
            .map(|edition| edition.to_string())
            .unwrap_or_default(),
        codes,
    })
}
