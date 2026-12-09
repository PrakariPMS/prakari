use std::collections::BTreeSet;
use std::fmt::Write as _;

use chrono::NaiveDate;
use rusqlite::params;

use crate::commands::{self, CommandError, CommandRequest, ReportExportAudit};
use crate::dates::{SqlDate, SqlInstant, instant_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::reports::{self, ReportScope};

pub const PRACTICE_EXPORT: &str = "practice_export";
const PRACTICE_TABLE: &str = "practice";
const EXPORT_FORMAT: &str = "SQLite 3 + TSV document manifest + Markdown data dictionary";
const OFFICE_CHART_ROLE: &str = "office";
const PHI_EXPORT: Access = Access {
    permission: Permission::PhiExport,
    office_id: None,
};
const TABLE_LIST_SQL: &str = "SELECT name FROM sqlite_schema \
     WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name";
const DEBIT_SQL: &str = "SELECT COALESCE(SUM(debit_cents), 0) FROM journal_line";
const CREDIT_SQL: &str = "SELECT COALESCE(SUM(credit_cents), 0) FROM journal_line";
const RECEIVABLE_SQL: &str = "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
     FROM journal_line line JOIN account ON account.id = line.account_id \
     WHERE account.role = 'accounts_receivable'";
const RECEIVABLE_LINES_SQL: &str = "SELECT line.id, line.debit_cents - line.credit_cents, \
     chart.role, line.responsible_person_id IS NOT NULL, entry.occurred_on \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     LEFT JOIN chart ON chart.id = line.chart_id \
     WHERE account.role = 'accounts_receivable' ORDER BY line.id";
const DOCUMENT_ROWS_SQL: &str = "SELECT document.id, chart.patient_id, document.chart_id, \
     document.kind, document.status, document.relative_path, document.checksum, \
     document.teeth, COALESCE(document.procedure_id, ''), COALESCE(document.acquired_on, ''), \
     document.media_type \
     FROM document JOIN chart ON chart.id = document.chart_id ORDER BY document.id";
const EXPORT_RECORD_SET_LABELS: [&str; 12] = [
    "Demographics",
    "Guardians",
    "Coverage",
    "Appointments",
    "Treatment plans",
    "Procedures",
    "Clinical notes",
    "Perio exams",
    "Medical history",
    "Consents",
    "Ledger",
    "Documents",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportTableCount {
    pub name: String,
    pub row_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDocumentManifestRow {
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeExportCounts {
    pub patients: i64,
    pub persons: i64,
    pub guardians: i64,
    pub coverages: i64,
    pub insurance_plans: i64,
    pub appointments: i64,
    pub plans: i64,
    pub procedures: i64,
    pub clinical_notes: i64,
    pub perio_exams: i64,
    pub medical_history_entries: i64,
    pub consents: i64,
    pub prescriptions: i64,
    pub referrals: i64,
    pub journal_entries: i64,
    pub journal_lines: i64,
    pub receipts: i64,
    pub refunds: i64,
    pub recoupments: i64,
    pub documents: i64,
    pub imported_claims: i64,
}

impl PracticeExportCounts {
    fn total_records(&self) -> i64 {
        self.patients
            + self.guardians
            + self.coverages
            + self.appointments
            + self.plans
            + self.procedures
            + self.clinical_notes
            + self.perio_exams
            + self.medical_history_entries
            + self.consents
            + self.prescriptions
            + self.referrals
            + self.journal_lines
            + self.documents
            + self.imported_claims
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeExportPackage {
    pub export_id: String,
    pub exported_at: String,
    pub practice_name: String,
    pub format: String,
    pub reconciliation_ok: bool,
    pub ledger_balanced: bool,
    pub receivable_cents: i64,
    pub ar_report_cents: i64,
    pub counts: PracticeExportCounts,
    pub tables: Vec<ExportTableCount>,
    pub documents_manifest: Vec<ExportDocumentManifestRow>,
    pub dictionary_markdown: String,
}

pub fn record_export(db: &Db, request: &CommandRequest) -> Result<String, CommandError> {
    commands::run(
        db,
        PRACTICE_EXPORT,
        request,
        PHI_EXPORT,
        |db, command_id| {
            let practice_id = local_time::the_practice_id(db)?;
            let counts = read_counts(db)?;
            let labels: Vec<String> = EXPORT_RECORD_SET_LABELS
                .iter()
                .map(|label| (*label).to_string())
                .collect();
            let export_id = commands::record_report_export(
                db,
                SqlInstant(db.now_utc()),
                &ReportExportAudit {
                    user_id: request.user_id,
                    patient_id: None,
                    practice_id: &practice_id,
                    report: PRACTICE_EXPORT,
                    query: "",
                    row_count: counts.total_records(),
                    columns: &labels,
                    phi: true,
                },
            )?;
            commands::audit_success(
                db,
                request,
                PRACTICE_EXPORT,
                PRACTICE_TABLE,
                &practice_id,
                None,
                command_id,
            )?;
            Ok(export_id)
        },
    )
}

pub fn practice_export(
    db: &Db,
    request: &CommandRequest,
) -> Result<PracticeExportPackage, CommandError> {
    let export_id = record_export(db, request)?;
    build_package(db, export_id)
}

pub fn build_package(db: &Db, export_id: String) -> Result<PracticeExportPackage, CommandError> {
    db.in_transaction(|db| build_package_in_tx(db, export_id))
}

fn build_package_in_tx(db: &Db, export_id: String) -> Result<PracticeExportPackage, CommandError> {
    let (practice_id, practice_name): (String, String) =
        db.conn()
            .query_row("SELECT id, name FROM practice", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
    let now_utc = db.now_utc();
    let as_of = local_time::practice_date_at(db, &practice_id, now_utc)?;
    let counts = read_counts(db)?;
    let debits = scalar(db, DEBIT_SQL)?;
    let credits = scalar(db, CREDIT_SQL)?;
    let ledger_balanced = debits == credits;
    let receivable_cents = scalar(db, RECEIVABLE_SQL)?;
    let ar_people = reports::accounts_receivable_by_responsible_unaudited(
        db,
        &ReportScope {
            practice_id: &practice_id,
            as_of,
            office_id: None,
        },
    )?;
    let ar_report_cents: i64 = ar_people
        .iter()
        .map(|person| person.receivable.total_cents)
        .sum();
    let ar_line_ids: BTreeSet<i64> = ar_people
        .iter()
        .flat_map(|person| person.receivable.line_ids.iter().copied())
        .collect();
    let ar_ties = receivable_ties(db, as_of, receivable_cents, ar_report_cents, &ar_line_ids)?;
    let tables = read_table_counts(db)?;
    let documents_manifest = read_documents_manifest(db)?;
    let dictionary_markdown = dictionary_markdown(db)?;
    Ok(PracticeExportPackage {
        export_id,
        exported_at: instant_text(now_utc),
        practice_name,
        format: EXPORT_FORMAT.to_string(),
        reconciliation_ok: ledger_balanced && ar_ties,
        ledger_balanced,
        receivable_cents,
        ar_report_cents,
        counts,
        tables,
        documents_manifest,
        dictionary_markdown,
    })
}

fn receivable_ties(
    db: &Db,
    as_of: NaiveDate,
    receivable_cents: i64,
    ar_report_cents: i64,
    ar_line_ids: &BTreeSet<i64>,
) -> rusqlite::Result<bool> {
    let mut statement = db.conn().prepare(RECEIVABLE_LINES_SQL)?;
    let lines = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, SqlDate>(4)?.0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut explained_cents: i64 = 0;
    for (id, cents, chart_role, has_person, occurred_on) in lines {
        if ar_line_ids.contains(&id) {
            continue;
        }
        let explained =
            chart_role.as_deref() != Some(OFFICE_CHART_ROLE) || !has_person || occurred_on > as_of;
        if !explained {
            return Ok(false);
        }
        explained_cents += cents;
    }
    Ok(receivable_cents - ar_report_cents == explained_cents)
}

fn scalar(db: &Db, sql: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(sql, [], |row| row.get(0))
}

fn read_counts(db: &Db) -> rusqlite::Result<PracticeExportCounts> {
    let allergies = scalar(db, "SELECT COUNT(*) FROM allergy")?;
    let medications = scalar(db, "SELECT COUNT(*) FROM medication")?;
    let problems = scalar(db, "SELECT COUNT(*) FROM problem")?;
    let risk_flags = scalar(db, "SELECT COUNT(*) FROM risk_flag")?;
    let vital_signs = scalar(db, "SELECT COUNT(*) FROM vital_sign")?;
    let outgoing_referrals = scalar(db, "SELECT COUNT(*) FROM outgoing_referral")?;
    let incoming_referrals = scalar(db, "SELECT COUNT(*) FROM incoming_referral")?;
    Ok(PracticeExportCounts {
        patients: scalar(db, "SELECT COUNT(*) FROM patient")?,
        persons: scalar(db, "SELECT COUNT(*) FROM person")?,
        guardians: scalar(db, "SELECT COUNT(*) FROM responsible_party")?,
        coverages: scalar(db, "SELECT COUNT(*) FROM coverage")?,
        insurance_plans: scalar(db, "SELECT COUNT(*) FROM insurance_plan")?,
        appointments: scalar(db, "SELECT COUNT(*) FROM appointment")?,
        plans: crate::chart_events::plan::count_all(db)?,
        procedures: scalar(db, "SELECT COUNT(*) FROM procedure")?,
        clinical_notes: scalar(db, "SELECT COUNT(*) FROM note")?,
        perio_exams: scalar(db, "SELECT COUNT(*) FROM perio_exam")?,
        medical_history_entries: allergies + medications + problems + risk_flags + vital_signs,
        consents: scalar(db, "SELECT COUNT(*) FROM form_signature")?,
        prescriptions: scalar(db, "SELECT COUNT(*) FROM prescription")?,
        referrals: outgoing_referrals + incoming_referrals,
        journal_entries: scalar(db, "SELECT COUNT(*) FROM journal_entry")?,
        journal_lines: scalar(db, "SELECT COUNT(*) FROM journal_line")?,
        receipts: scalar(db, "SELECT COUNT(*) FROM receipt")?,
        refunds: scalar(db, "SELECT COUNT(*) FROM refund")?,
        recoupments: scalar(db, "SELECT COUNT(*) FROM recoupment")?,
        documents: scalar(db, "SELECT COUNT(*) FROM document")?,
        imported_claims: scalar(db, "SELECT COUNT(*) FROM imported_claim")?,
    })
}

fn read_table_counts(db: &Db) -> rusqlite::Result<Vec<ExportTableCount>> {
    let names = table_names(db)?;
    let mut counts = Vec::with_capacity(names.len());
    for name in names {
        let row_count = scalar(db, &format!("SELECT COUNT(*) FROM {}", quoted(&name)))?;
        counts.push(ExportTableCount { name, row_count });
    }
    Ok(counts)
}

fn read_documents_manifest(db: &Db) -> rusqlite::Result<Vec<ExportDocumentManifestRow>> {
    let mut statement = db.conn().prepare(DOCUMENT_ROWS_SQL)?;
    statement
        .query_map([], |row| {
            Ok(ExportDocumentManifestRow {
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
            })
        })?
        .collect()
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn table_names(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(TABLE_LIST_SQL)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect()
}

struct ColumnInfo {
    name: String,
    declared_type: String,
    not_null: bool,
    primary_key_position: i64,
}

pub fn dictionary_markdown(db: &Db) -> rusqlite::Result<String> {
    let mut text = String::from(
        "# Data dictionary\n\n\
         Generated from the schema of the exported database file, so it describes exactly the file next to it. \
         Open the file with any SQLite tool. Money is stored as whole cents in columns ending `_cents`. \
        \n",
    );
    for table in table_names(db)? {
        write_table(db, &table, &mut text)?;
    }
    Ok(text)
}

fn write_table(db: &Db, table: &str, text: &mut String) -> rusqlite::Result<()> {
    let columns = columns_of(db, table)?;
    let references = references_of(db, table)?;
    let unique = unique_keys_of(db, table)?;
    let _ = writeln!(text, "\n## {table}\n");
    let _ = writeln!(text, "| Column | Type | Null | Key | References |");
    let _ = writeln!(text, "|---|---|---|---|---|");
    let composite = columns
        .iter()
        .filter(|column| column.primary_key_position > 0)
        .count()
        > 1;
    for column in &columns {
        let key = key_text(column, composite, &unique);
        let reference = references
            .iter()
            .filter(|(from, _)| *from == column.name)
            .map(|(_, target)| target.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            text,
            "| {} | {} | {} | {key} | {reference} |",
            column.name,
            column.declared_type,
            if column.not_null { "NOT NULL" } else { "null" },
        );
    }
    for key in unique.iter().filter(|key| key.len() > 1) {
        let _ = writeln!(text, "\nUnique together: {}", key.join(", "));
    }
    let _ = writeln!(text, "\n```sql\n{}\n```", create_statement(db, table)?);
    Ok(())
}

fn key_text(column: &ColumnInfo, composite: bool, unique: &[Vec<String>]) -> String {
    let mut parts = Vec::new();
    if column.primary_key_position > 0 {
        parts.push(if composite {
            format!("PK {}", column.primary_key_position)
        } else {
            "PK".to_string()
        });
    }
    if unique
        .iter()
        .any(|key| key.len() == 1 && key[0] == column.name)
    {
        parts.push("unique".to_string());
    }
    parts.join(", ")
}

fn columns_of(db: &Db, table: &str) -> rusqlite::Result<Vec<ColumnInfo>> {
    let mut statement = db
        .conn()
        .prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1) ORDER BY cid")?;
    statement
        .query_map([table], |row| {
            Ok(ColumnInfo {
                name: row.get(0)?,
                declared_type: row.get(1)?,
                not_null: row.get::<_, i64>(2)? != 0,
                primary_key_position: row.get(3)?,
            })
        })?
        .collect()
}

fn references_of(db: &Db, table: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT \"from\", \"table\", COALESCE(\"to\", '') \
         FROM pragma_foreign_key_list(?1) ORDER BY id, seq",
    )?;
    statement
        .query_map([table], |row| {
            let target: String = row.get(1)?;
            let column: String = row.get(2)?;
            let text = if column.is_empty() {
                target
            } else {
                format!("{target}.{column}")
            };
            Ok((row.get::<_, String>(0)?, text))
        })?
        .collect()
}

fn unique_keys_of(db: &Db, table: &str) -> rusqlite::Result<Vec<Vec<String>>> {
    let mut statement = db.conn().prepare(
        "SELECT name FROM pragma_index_list(?1) WHERE \"unique\" = 1 AND partial = 0 AND origin <> 'pk'",
    )?;
    let indexes = statement
        .query_map([table], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    indexes
        .iter()
        .map(|index| {
            let mut columns = db.conn().prepare(
                "SELECT COALESCE(name, '(expression)') FROM pragma_index_info(?1) ORDER BY seqno",
            )?;
            columns
                .query_map([index], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .collect()
}

fn create_statement(db: &Db, table: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
        params![table],
        |row| row.get(0),
    )
}
