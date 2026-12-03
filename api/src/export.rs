use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, FixedOffset, NaiveDate};
use prakari::backup;
use prakari::dates::SqlDate;
use prakari::db::{Clock, Db};
use prakari::local_time;
use prakari::practice_export;
use prakari::reports::{self, ReportScope};
use prakari::sha256::sha256_hex;

use crate::admin::AdminError;

pub const DATABASE_FILE: &str = "prakari.sqlite";
pub const DICTIONARY_FILE: &str = "dictionary.md";
pub const MANIFEST_FILE: &str = "documents.tsv";
pub const RECONCILIATION_FILE: &str = "reconciliation.txt";
pub const DOCUMENTS_FOLDER: &str = "documents";
pub const MANIFEST_HEADER: [&str; 15] = [
    "id",
    "patient_id",
    "chart_id",
    "kind",
    "status",
    "file_name",
    "relative_path",
    "bytes",
    "sha256",
    "recorded_sha256",
    "file",
    "teeth",
    "procedure_id",
    "acquired_on",
    "media_type",
];
const TABLE_LIST_SQL: &str = "SELECT name FROM sqlite_schema \
     WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name";
const PATIENT_COUNT_SQL: &str = "SELECT COUNT(*) FROM patient";
const DOCUMENT_COUNT_SQL: &str = "SELECT COUNT(*) FROM document";
const LEDGER_COUNT_SQL: &str = "SELECT COUNT(*) FROM journal_line";
const DEBIT_SQL: &str = "SELECT COALESCE(SUM(debit_cents), 0) FROM journal_line";
const CREDIT_SQL: &str = "SELECT COALESCE(SUM(credit_cents), 0) FROM journal_line";
const RECEIVABLE_SQL: &str = "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
     FROM journal_line line JOIN account ON account.id = line.account_id \
     WHERE account.role = 'accounts_receivable'";
const PRACTICE_SQL: &str = "SELECT id FROM practice";
const RECEIVABLE_LINES_SQL: &str = "SELECT line.id, line.debit_cents - line.credit_cents, \
     chart.role, line.responsible_person_id IS NOT NULL, entry.occurred_on \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     LEFT JOIN chart ON chart.id = line.chart_id \
     WHERE account.role = 'accounts_receivable' ORDER BY line.id";
const OFFICE_CHART_ROLE: &str = "office";
const EXCEPTIONS_HEADER: &str = "Exceptions (accounts receivable lines the A/R report leaves out):";
const DOCUMENT_ROWS_SQL: &str = "SELECT document.id, chart.patient_id, document.chart_id, \
     document.kind, document.status, document.relative_path, document.checksum, \
     document.teeth, COALESCE(document.procedure_id, ''), COALESCE(document.acquired_on, ''), \
     document.media_type \
     FROM document JOIN chart ON chart.id = document.chart_id ORDER BY document.id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Present,
    Missing,
    ChecksumDiffers,
    UnsafePath,
    NotCopied,
}

impl FileState {
    pub const fn as_str(self) -> &'static str {
        match self {
            FileState::Present => "present",
            FileState::Missing => "missing",
            FileState::ChecksumDiffers => "checksum_differs",
            FileState::UnsafePath => "unsafe_path",
            FileState::NotCopied => "not_copied",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestRow {
    pub id: String,
    pub patient_id: String,
    pub chart_id: String,
    pub kind: String,
    pub status: String,
    pub relative_path: String,
    pub recorded_sha256: String,
    pub teeth: String,
    pub procedure_id: String,
    pub acquired_on: String,
    pub media_type: String,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub state: FileState,
    pub copy_failure: Option<String>,
}

impl ManifestRow {
    fn file_name(&self) -> &str {
        self.relative_path
            .rsplit('/')
            .next()
            .unwrap_or(&self.relative_path)
    }

    fn fields(&self) -> Vec<String> {
        vec![
            self.id.clone(),
            self.patient_id.clone(),
            self.chart_id.clone(),
            self.kind.clone(),
            self.status.clone(),
            self.file_name().to_string(),
            self.relative_path.clone(),
            self.bytes
                .map(|bytes| bytes.to_string())
                .unwrap_or_default(),
            self.sha256.clone().unwrap_or_default(),
            self.recorded_sha256.clone(),
            self.state.as_str().to_string(),
            self.teeth.clone(),
            self.procedure_id.clone(),
            self.acquired_on.clone(),
            self.media_type.clone(),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    pub label: String,
    pub source: i64,
    pub copy: i64,
}

impl Figure {
    pub fn matches(&self) -> bool {
        self.source == self.copy
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionReason {
    NotOnOfficeChart,
    NoResponsiblePerson,
    DatedAfterExportDay,
    NoReasonFound,
}

impl ExceptionReason {
    const ALL: [ExceptionReason; 4] = [
        ExceptionReason::NotOnOfficeChart,
        ExceptionReason::NoResponsiblePerson,
        ExceptionReason::DatedAfterExportDay,
        ExceptionReason::NoReasonFound,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            ExceptionReason::NotOnOfficeChart => "not on an office chart (imported chart or none)",
            ExceptionReason::NoResponsiblePerson => "no responsible person",
            ExceptionReason::DatedAfterExportDay => "dated after the export day",
            ExceptionReason::NoReasonFound => "matching no reason",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub reason: ExceptionReason,
    pub lines: usize,
    pub cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivableTie {
    pub ledger_cents: i64,
    pub report_cents: i64,
    pub exceptions: Vec<Exception>,
    pub unexplained: Vec<i64>,
    pub missing: Vec<i64>,
}

impl ReceivableTie {
    pub fn exceptions_cents(&self) -> i64 {
        self.exceptions
            .iter()
            .map(|exception| exception.cents)
            .sum()
    }

    pub fn difference_cents(&self) -> i64 {
        self.ledger_cents - self.report_cents
    }

    pub fn ties(&self) -> bool {
        self.difference_cents() == self.exceptions_cents()
    }

    pub fn problems(&self) -> Vec<String> {
        let unexplained = self.unexplained.iter().map(|id| {
            format!("accounts receivable line {id} in the copy matches no exception reason")
        });
        let missing = self.missing.iter().map(|id| {
            format!("accounts receivable line {id} of the A/R report is missing from the copy")
        });
        let tie = (!self.ties()).then(|| {
            format!(
                "accounts receivable does not tie: the copy's ledger {} less the source's A/R report {} is {} cents, the exceptions are {} cents",
                self.ledger_cents,
                self.report_cents,
                self.difference_cents(),
                self.exceptions_cents()
            )
        });
        unexplained.chain(missing).chain(tie).collect()
    }

    fn text(&self) -> String {
        let mut text = String::new();
        let _ = writeln!(
            text,
            "Accounts receivable tie: the copy's ledger {} less the source's A/R report {} is {} cents; the exceptions are {} cents",
            self.ledger_cents,
            self.report_cents,
            self.difference_cents(),
            self.exceptions_cents()
        );
        if self.exceptions.is_empty() {
            let _ = writeln!(text, "{EXCEPTIONS_HEADER} none");
        } else {
            let _ = writeln!(text, "{EXCEPTIONS_HEADER}");
        }
        for exception in &self.exceptions {
            let _ = writeln!(
                text,
                "  {}: lines {}, cents {}",
                exception.reason.as_str(),
                exception.lines,
                exception.cents
            );
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    pub figures: Vec<Figure>,
    pub receivable_tie: ReceivableTie,
}

impl Reconciliation {
    pub fn differences(&self) -> Vec<&Figure> {
        self.figures
            .iter()
            .filter(|figure| !figure.matches())
            .collect()
    }

    pub fn figure(&self, label: &str) -> Option<&Figure> {
        self.figures.iter().find(|figure| figure.label == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    pub directory: PathBuf,
    pub exported_at: DateTime<FixedOffset>,
    pub reconciliation: Reconciliation,
    pub documents: Vec<ManifestRow>,
}

impl ExportReport {
    pub fn problems(&self) -> Vec<String> {
        let documents = self
            .documents
            .iter()
            .filter_map(|document| match document.state {
                FileState::Present => None,
                FileState::Missing => Some(format!(
                    "document file missing: {} (document {})",
                    document.relative_path, document.id
                )),
                FileState::ChecksumDiffers => Some(format!(
                    "document file differs from its registered checksum: {} (document {})",
                    document.relative_path, document.id
                )),
                FileState::UnsafePath => Some(format!(
                    "unsafe path, not read: {} (document {})",
                    document.relative_path, document.id
                )),
                FileState::NotCopied => Some(format!(
                    "document file could not be copied: {} (document {}): {}",
                    document.relative_path,
                    document.id,
                    document.copy_failure.as_deref().unwrap_or_default()
                )),
            });
        let figures = self.reconciliation.differences().into_iter().map(|figure| {
            format!(
                "{} differs: source {}, copy {}",
                figure.label, figure.source, figure.copy
            )
        });
        documents
            .chain(figures)
            .chain(self.reconciliation.receivable_tie.problems())
            .collect()
    }

    pub fn outcome(&self) -> Result<String, AdminError> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(self.summary());
        }
        Err(AdminError::Failed(format!(
            "{}\n{}",
            self.summary(),
            problems.join("\n")
        )))
    }

    pub fn reconciliation_text(&self) -> String {
        let mut text = String::new();
        let problems = self.problems();
        let verdict = if problems.is_empty() { "PASS" } else { "FAIL" };
        let _ = writeln!(text, "Reconciliation of the export: {verdict}");
        let _ = writeln!(
            text,
            "Exported at {}",
            self.exported_at.format("%Y-%m-%d %H:%M:%S %:z")
        );
        let _ = writeln!(text);
        let _ = writeln!(
            text,
            "{:<48} {:>16} {:>16}  result",
            "figure", "source", "copy"
        );
        for figure in &self.reconciliation.figures {
            let result = if figure.matches() { "match" } else { "DIFFERS" };
            let _ = writeln!(
                text,
                "{:<48} {:>16} {:>16}  {result}",
                figure.label, figure.source, figure.copy
            );
        }
        let _ = writeln!(text);
        text.push_str(&self.reconciliation.receivable_tie.text());
        let present = self
            .documents
            .iter()
            .filter(|document| document.state == FileState::Present)
            .count();
        let _ = writeln!(text);
        let _ = writeln!(
            text,
            "document files present and matching their checksum: {present} of {}",
            self.documents.len()
        );
        for problem in &problems {
            let _ = writeln!(text, "PROBLEM: {problem}");
        }
        text
    }

    pub fn summary(&self) -> String {
        let count = |label: &str| {
            self.reconciliation
                .figure(label)
                .map_or(0, |figure| figure.copy)
        };
        format!(
            "exported {} patients, {} documents and {} ledger lines to {}; accounts receivable {} cents in the copy",
            count(PATIENTS),
            self.documents.len(),
            count(LEDGER_LINES),
            self.directory.display(),
            count(RECEIVABLE)
        )
    }
}

pub const PATIENTS: &str = "patients";
pub const DOCUMENTS: &str = "documents";
pub const LEDGER_LINES: &str = "ledger lines";
pub const DEBITS: &str = "ledger debits (cents)";
pub const CREDITS: &str = "ledger credits (cents)";
pub const RECEIVABLE: &str = "accounts receivable (cents)";
pub const RECEIVABLE_REPORT: &str = "accounts receivable, A/R report (cents)";
const TABLE_ROWS_PREFIX: &str = "rows in ";

fn failed(failure: impl fmt::Display) -> AdminError {
    AdminError::Failed(failure.to_string())
}

fn io_failure(path: &Path) -> impl FnOnce(io::Error) -> AdminError {
    let path = path.to_path_buf();
    move |failure| AdminError::Failed(format!("{}: {failure}", path.display()))
}

pub fn export(
    source: &Path,
    share: Option<&Path>,
    to: &Path,
    clock: Clock,
) -> Result<ExportReport, AdminError> {
    export_after_copy(source, share, to, clock, |_| Ok(()))
}

pub fn export_after_copy(
    source: &Path,
    share: Option<&Path>,
    to: &Path,
    clock: Clock,
    after_copy: impl FnOnce(&Path) -> Result<(), AdminError>,
) -> Result<ExportReport, AdminError> {
    let now = clock.now();
    let source_db = Db::open_prakari_for_reading(source, clock).map_err(failed)?;
    let scope = receivable_scope(&source_db, now)?;
    prepare_directory(to)?;
    let copy = to.join(DATABASE_FILE);
    backup::backup(source, &copy, now).map_err(failed)?;
    after_copy(&copy)?;
    let (reconciliation, dictionary, rows) = read_copy(&source_db, &copy, clock, &scope)?;
    let documents = copy_documents(rows, share, &to.join(DOCUMENTS_FOLDER));
    let reconciliation = with_document_figures(reconciliation, &documents);
    let report = ExportReport {
        directory: to.to_path_buf(),
        exported_at: now,
        reconciliation,
        documents,
    };
    write_file(&to.join(DICTIONARY_FILE), &dictionary)?;
    write_file(&to.join(MANIFEST_FILE), &manifest_text(&report.documents))?;
    write_file(&to.join(RECONCILIATION_FILE), &report.reconciliation_text())?;
    Ok(report)
}

fn prepare_directory(to: &Path) -> Result<(), AdminError> {
    if to.exists() {
        let mut entries = fs::read_dir(to).map_err(|_| {
            AdminError::Failed(format!(
                "{} is not a folder it can export into",
                to.display()
            ))
        })?;
        if entries.next().is_some() {
            return Err(AdminError::Failed(format!(
                "{} is not empty; export into a new or empty folder",
                to.display()
            )));
        }
        return Ok(());
    }
    fs::create_dir_all(to).map_err(io_failure(to))
}

fn write_file(path: &Path, text: &str) -> Result<(), AdminError> {
    fs::write(path, text).map_err(io_failure(path))
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn scalar(db: &Db, sql: &str) -> Result<i64, AdminError> {
    db.conn()
        .query_row(sql, [], |row| row.get(0))
        .map_err(failed)
}

fn table_names(db: &Db) -> Result<Vec<String>, AdminError> {
    let mut statement = db.conn().prepare(TABLE_LIST_SQL).map_err(failed)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(failed)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)
}

type Counted = Vec<(String, i64)>;

struct ReceivableScope {
    practice_id: String,
    as_of: NaiveDate,
}

struct ReportRead {
    total_cents: i64,
    line_ids: BTreeSet<i64>,
}

struct LedgerLine {
    id: i64,
    cents: i64,
    chart_role: Option<String>,
    has_person: bool,
    occurred_on: NaiveDate,
}

fn receivable_scope(db: &Db, now: DateTime<FixedOffset>) -> Result<ReceivableScope, AdminError> {
    let practice_id: String = db
        .conn()
        .query_row(PRACTICE_SQL, [], |row| row.get(0))
        .map_err(failed)?;
    let as_of = local_time::practice_date_at(db, &practice_id, now.naive_utc())
        .map_err(|failure| failed(format!("{failure:?}")))?;
    Ok(ReceivableScope { practice_id, as_of })
}

fn receivable_report(db: &Db, scope: &ReceivableScope) -> Result<ReportRead, AdminError> {
    let people = reports::accounts_receivable_by_responsible_unaudited(
        db,
        &ReportScope {
            practice_id: &scope.practice_id,
            as_of: scope.as_of,
            office_id: None,
        },
    )
    .map_err(failed)?;
    Ok(ReportRead {
        total_cents: people
            .iter()
            .map(|person| person.receivable.total_cents)
            .sum(),
        line_ids: people
            .iter()
            .flat_map(|person| person.receivable.line_ids.iter().copied())
            .collect(),
    })
}

fn receivable_ledger(db: &Db) -> Result<Vec<LedgerLine>, AdminError> {
    let mut statement = db.conn().prepare(RECEIVABLE_LINES_SQL).map_err(failed)?;
    statement
        .query_map([], |row| {
            Ok(LedgerLine {
                id: row.get(0)?,
                cents: row.get(1)?,
                chart_role: row.get(2)?,
                has_person: row.get(3)?,
                occurred_on: row.get::<_, SqlDate>(4)?.0,
            })
        })
        .map_err(failed)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)
}

fn reason_of(line: &LedgerLine, as_of: NaiveDate) -> ExceptionReason {
    if line.chart_role.as_deref() != Some(OFFICE_CHART_ROLE) {
        ExceptionReason::NotOnOfficeChart
    } else if !line.has_person {
        ExceptionReason::NoResponsiblePerson
    } else if line.occurred_on > as_of {
        ExceptionReason::DatedAfterExportDay
    } else {
        ExceptionReason::NoReasonFound
    }
}

fn receivable_tie(
    copy_db: &Db,
    scope: &ReceivableScope,
    reports: (&ReportRead, &ReportRead),
    ledger_cents: i64,
) -> Result<ReceivableTie, AdminError> {
    let (source_report, copy_report) = reports;
    let ledger = receivable_ledger(copy_db)?;
    let left_out: Vec<(&LedgerLine, ExceptionReason)> = ledger
        .iter()
        .filter(|line| !copy_report.line_ids.contains(&line.id))
        .map(|line| (line, reason_of(line, scope.as_of)))
        .collect();
    let exceptions = ExceptionReason::ALL
        .into_iter()
        .filter_map(|reason| {
            let lines: Vec<&LedgerLine> = left_out
                .iter()
                .filter(|(_, found)| *found == reason)
                .map(|(line, _)| *line)
                .collect();
            (!lines.is_empty()).then(|| Exception {
                reason,
                lines: lines.len(),
                cents: lines.iter().map(|line| line.cents).sum(),
            })
        })
        .collect();
    let in_copy: BTreeSet<i64> = ledger.iter().map(|line| line.id).collect();
    Ok(ReceivableTie {
        ledger_cents,
        report_cents: source_report.total_cents,
        exceptions,
        unexplained: left_out
            .iter()
            .filter(|(_, reason)| *reason == ExceptionReason::NoReasonFound)
            .map(|(line, _)| line.id)
            .collect(),
        missing: source_report
            .line_ids
            .iter()
            .filter(|id| !in_copy.contains(id))
            .copied()
            .collect(),
    })
}

fn figures_of(db: &Db, receivable_report_cents: i64) -> Result<Counted, AdminError> {
    let mut figures: Counted = Vec::new();
    for table in table_names(db)? {
        let rows = scalar(db, &format!("SELECT COUNT(*) FROM {}", quoted(&table)))?;
        figures.push((format!("{TABLE_ROWS_PREFIX}{table}"), rows));
    }
    figures.push((PATIENTS.to_string(), scalar(db, PATIENT_COUNT_SQL)?));
    figures.push((DOCUMENTS.to_string(), scalar(db, DOCUMENT_COUNT_SQL)?));
    figures.push((LEDGER_LINES.to_string(), scalar(db, LEDGER_COUNT_SQL)?));
    figures.push((DEBITS.to_string(), scalar(db, DEBIT_SQL)?));
    figures.push((CREDITS.to_string(), scalar(db, CREDIT_SQL)?));
    figures.push((RECEIVABLE.to_string(), scalar(db, RECEIVABLE_SQL)?));
    figures.push((RECEIVABLE_REPORT.to_string(), receivable_report_cents));
    Ok(figures)
}

fn read_copy(
    source_db: &Db,
    copy: &Path,
    clock: Clock,
    scope: &ReceivableScope,
) -> Result<(Reconciliation, String, Vec<ManifestRow>), AdminError> {
    let source_report = receivable_report(source_db, scope)?;
    let source_figures = figures_of(source_db, source_report.total_cents)?;
    let copy_db = Db::open_prakari_for_reading(copy, clock).map_err(failed)?;
    read_open_copy(&copy_db, source_figures, &source_report, scope)
}

fn read_open_copy(
    copy_db: &Db,
    source_figures: Counted,
    source_report: &ReportRead,
    scope: &ReceivableScope,
) -> Result<(Reconciliation, String, Vec<ManifestRow>), AdminError> {
    let copy_report = receivable_report(copy_db, scope)?;
    let copy_figures = figures_of(copy_db, copy_report.total_cents)?;
    let ledger_cents = copy_figures
        .iter()
        .find(|(label, _)| label == RECEIVABLE)
        .map_or(0, |(_, cents)| *cents);
    let receivable_tie =
        receivable_tie(copy_db, scope, (source_report, &copy_report), ledger_cents)?;
    let figures = source_figures
        .into_iter()
        .map(|(label, source)| {
            let copy = copy_figures
                .iter()
                .find(|(copy_label, _)| *copy_label == label)
                .map_or(0, |(_, copy)| *copy);
            Figure {
                label,
                source,
                copy,
            }
        })
        .collect();
    Ok((
        Reconciliation {
            figures,
            receivable_tie,
        },
        practice_export::dictionary_markdown(copy_db).map_err(failed)?,
        manifest_rows(copy_db)?,
    ))
}

fn manifest_rows(db: &Db) -> Result<Vec<ManifestRow>, AdminError> {
    let mut statement = db.conn().prepare(DOCUMENT_ROWS_SQL).map_err(failed)?;
    statement
        .query_map([], |row| {
            Ok(ManifestRow {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                chart_id: row.get(2)?,
                kind: row.get(3)?,
                status: row.get(4)?,
                relative_path: row.get(5)?,
                recorded_sha256: row.get(6)?,
                teeth: row.get(7)?,
                procedure_id: row.get(8)?,
                acquired_on: row.get(9)?,
                media_type: row.get(10)?,
                bytes: None,
                sha256: None,
                state: FileState::Missing,
                copy_failure: None,
            })
        })
        .map_err(failed)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(failed)
}

fn safe_relative(relative_path: &str) -> Option<PathBuf> {
    let path = Path::new(relative_path);
    path.components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then(|| path.to_path_buf())
}

fn copy_documents(
    rows: Vec<ManifestRow>,
    share: Option<&Path>,
    destination: &Path,
) -> Vec<ManifestRow> {
    rows.into_iter()
        .map(|row| copy_document(row, share, destination))
        .collect()
}

fn copy_document(mut row: ManifestRow, share: Option<&Path>, destination: &Path) -> ManifestRow {
    let Some(relative) = safe_relative(&row.relative_path) else {
        row.state = FileState::UnsafePath;
        return row;
    };
    let Some(bytes) = share.and_then(|share| fs::read(share.join(&relative)).ok()) else {
        return row;
    };
    let sha256 = sha256_hex(&bytes);
    row.bytes = Some(bytes.len() as u64);
    row.state = if sha256 == row.recorded_sha256 {
        FileState::Present
    } else {
        FileState::ChecksumDiffers
    };
    row.sha256 = Some(sha256);
    if let Err(failure) = write_document(&destination.join(&relative), &bytes) {
        row.state = FileState::NotCopied;
        row.copy_failure = Some(failure.to_string());
    }
    row
}

fn write_document(target: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(target, bytes)
}

fn with_document_figures(
    mut reconciliation: Reconciliation,
    documents: &[ManifestRow],
) -> Reconciliation {
    let listed = documents.len() as i64;
    if let Some(figure) = reconciliation
        .figures
        .iter_mut()
        .find(|figure| figure.label == DOCUMENTS)
    {
        figure.copy = listed;
    }
    reconciliation
}

fn tsv_field(field: &str) -> String {
    field.replace(['\t', '\n', '\r'], " ")
}

fn manifest_text(documents: &[ManifestRow]) -> String {
    let mut text = MANIFEST_HEADER.join("\t");
    text.push('\n');
    for document in documents {
        let line: Vec<String> = document.fields().iter().map(|f| tsv_field(f)).collect();
        text.push_str(&line.join("\t"));
        text.push('\n');
    }
    text
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyExportReport {
    pub documents_verified: usize,
    pub checksum_mismatches: usize,
    pub missing_files: usize,
    pub association_mismatches: usize,
    pub foreign_key_violations: usize,
    pub integrity_ok: bool,
    pub accounts_receivable_cents: i64,
    pub reconciliation_ar_cents: i64,
    pub ar_variance_cents: i64,
    pub debits_cents: i64,
    pub credits_cents: i64,
    pub problems: Vec<String>,
}

impl VerifyExportReport {
    pub fn summary(&self) -> String {
        format!(
            "verified export: integrity={}, documents={}, checksum_mismatches={}, missing_files={}, association_mismatches={}, fk_violations={}, ar_cents={}, ar_variance_cents={}, debits_cents={}, credits_cents={}",
            if self.integrity_ok { "ok" } else { "failed" },
            self.documents_verified,
            self.checksum_mismatches,
            self.missing_files,
            self.association_mismatches,
            self.foreign_key_violations,
            self.accounts_receivable_cents,
            self.ar_variance_cents,
            self.debits_cents,
            self.credits_cents,
        )
    }

    pub fn outcome(&self) -> Result<String, AdminError> {
        if self.problems.is_empty() {
            Ok(self.summary())
        } else {
            Err(AdminError::Failed(format!(
                "{}\n{}",
                self.summary(),
                self.problems.join("\n")
            )))
        }
    }
}

fn parse_reconciliation_figure(reconciliation_text: &str, label: &str) -> Option<i64> {
    for line in reconciliation_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(label) {
            let mut parts = rest.split_whitespace();
            let _source = parts.next()?.parse::<i64>().ok()?;
            let copy = parts.next()?.parse::<i64>().ok()?;
            return Some(copy);
        }
    }
    None
}

pub fn verify_export(export_dir: &Path, clock: Clock) -> Result<VerifyExportReport, AdminError> {
    let mut problems = Vec::new();
    for required in [
        DATABASE_FILE,
        DICTIONARY_FILE,
        MANIFEST_FILE,
        RECONCILIATION_FILE,
    ] {
        let path = export_dir.join(required);
        if !path.is_file() {
            problems.push(format!("missing required export file: {required}"));
        }
    }
    let docs_dir = export_dir.join(DOCUMENTS_FOLDER);
    if !docs_dir.is_dir() {
        problems.push(format!(
            "missing required export folder: {DOCUMENTS_FOLDER}"
        ));
    }
    if !problems.is_empty() {
        return Err(AdminError::Failed(problems.join("\n")));
    }

    let db_path = export_dir.join(DATABASE_FILE);
    let db = Db::open_prakari_for_reading(&db_path, clock).map_err(failed)?;
    let integrity: String = db
        .conn()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(failed)?;
    let integrity_ok = integrity == "ok";
    if !integrity_ok {
        problems.push(format!("sqlite integrity_check failed: {integrity}"));
    }
    let fk_violations: usize = db
        .conn()
        .prepare("PRAGMA foreign_key_check")
        .map_err(failed)?
        .query_map([], |_row| Ok(()))
        .map_err(failed)?
        .count();
    if fk_violations > 0 {
        problems.push(format!(
            "sqlite foreign_key_check found {fk_violations} violation(s)"
        ));
    }

    let db_rows = manifest_rows(&db)?;
    let manifest_raw = fs::read_to_string(export_dir.join(MANIFEST_FILE)).map_err(failed)?;
    let mut lines = manifest_raw.lines();
    let header_line = lines.next().unwrap_or_default();
    if header_line != MANIFEST_HEADER.join("\t") {
        problems.push("documents.tsv header does not match expected columns".to_string());
    }
    let mut tsv_rows: Vec<Vec<&str>> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        tsv_rows.push(line.split('\t').collect());
    }
    if tsv_rows.len() != db_rows.len() {
        problems.push(format!(
            "documents.tsv row count ({}) differs from prakari.sqlite document count ({})",
            tsv_rows.len(),
            db_rows.len()
        ));
    }

    let mut documents_verified = 0usize;
    let mut checksum_mismatches = 0usize;
    let mut missing_files = 0usize;
    let mut association_mismatches = 0usize;

    for (index, db_row) in db_rows.iter().enumerate() {
        let Some(fields) = tsv_rows.get(index) else {
            association_mismatches += 1;
            continue;
        };
        if fields.len() < MANIFEST_HEADER.len()
            || fields[0] != db_row.id
            || fields[1] != db_row.patient_id
            || fields[2] != db_row.chart_id
            || fields[6] != db_row.relative_path
            || fields[9] != db_row.recorded_sha256
            || fields[12] != db_row.procedure_id
        {
            association_mismatches += 1;
            problems.push(format!(
                "documents.tsv association mismatch for document {}",
                db_row.id
            ));
        }
        let Some(relative) = safe_relative(&db_row.relative_path) else {
            missing_files += 1;
            problems.push(format!("unsafe document path: {}", db_row.relative_path));
            continue;
        };
        let file_path = docs_dir.join(&relative);
        match fs::read(&file_path) {
            Ok(bytes) => {
                let actual_sha = sha256_hex(&bytes);
                if actual_sha != db_row.recorded_sha256
                    || fields.get(8).copied() != Some(actual_sha.as_str())
                {
                    checksum_mismatches += 1;
                    problems.push(format!(
                        "checksum mismatch for document {} ({})",
                        db_row.id, db_row.relative_path
                    ));
                } else {
                    documents_verified += 1;
                }
            }
            Err(_) => {
                missing_files += 1;
                problems.push(format!(
                    "missing exported document file: {}",
                    db_row.relative_path
                ));
            }
        }
    }

    let reconciliation_raw =
        fs::read_to_string(export_dir.join(RECONCILIATION_FILE)).map_err(failed)?;
    if !reconciliation_raw.contains("Reconciliation of the export: PASS") {
        problems.push("reconciliation.txt does not report PASS".to_string());
    }
    let accounts_receivable_cents = scalar(&db, RECEIVABLE_SQL)?;
    let debits_cents = scalar(&db, DEBIT_SQL)?;
    let credits_cents = scalar(&db, CREDIT_SQL)?;
    if debits_cents != credits_cents {
        problems.push(format!(
            "unbalanced ledger: debits {debits_cents} != credits {credits_cents}"
        ));
    }
    let reconciliation_ar_cents = parse_reconciliation_figure(&reconciliation_raw, RECEIVABLE)
        .unwrap_or_else(|| {
            problems
                .push("reconciliation.txt missing accounts_receivable_cents figure".to_string());
            0
        });
    let ar_variance_cents = accounts_receivable_cents - reconciliation_ar_cents;
    if ar_variance_cents != 0 {
        problems.push(format!(
            "accounts receivable variance: db {accounts_receivable_cents} vs reconciliation {reconciliation_ar_cents}"
        ));
    }

    Ok(VerifyExportReport {
        documents_verified,
        checksum_mismatches,
        missing_files,
        association_mismatches,
        foreign_key_violations: fk_violations,
        integrity_ok,
        accounts_receivable_cents,
        reconciliation_ar_cents,
        ar_variance_cents,
        debits_cents,
        credits_cents,
        problems,
    })
}
