use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use api::admin::{self, AdminError, Command};
use api::export::{self, FileState};
use chrono::{Days, FixedOffset, NaiveDate, TimeZone};
use prakari::chart_events::{self, StreamType};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::demo;
use prakari::documents::{DocumentKind, NewDocument, register_document};
use prakari::history::{self, EntryDetails, HistoryAction};
use prakari::imports::{self, ExternalChart};
use prakari::notes::{self, NewRevision, NoteSignature, RevisionDetails};
use prakari::reports::{self, ReportScope};
use prakari::sha256::sha256_hex;

use crate::backup::{run_admin, text};
use crate::common::{TempDir, unique_temp_dir};

const RECORDER_ID: &str = "01JD00000000000000000EXP01";
const RADIOGRAPH_BYTES: &[u8] = b"radiograph bytes of tooth eight";
const PHOTO_BYTES: &[u8] = b"intraoral photo bytes";
const RADIOGRAPH_NAME: &str = "bitewing.png";
const PHOTO_NAME: &str = "front.jpg";
const RADIOGRAPH_DATE: &str = "2026-03-14";
const TOOTH: &str = "8";
const EXPORT_FILES: [&str; 5] = [
    "dictionary.md",
    "documents",
    "documents.tsv",
    "prakari.sqlite",
    "reconciliation.txt",
];
const RECEIVABLE_SQL: &str = "SELECT SUM(debit_cents) - SUM(credit_cents) FROM journal_line \
     WHERE account_id IN (SELECT id FROM account WHERE role = 'accounts_receivable')";

struct Office {
    clock: Clock,
    _directory: TempDir,
    database: PathBuf,
    share: PathBuf,
    destination: PathBuf,
    patient_id: String,
    chart_id: String,
    procedure_id: String,
    radiograph_id: String,
    photo_id: String,
    radiograph_path: String,
    photo_path: String,
}

fn scalar_text(db: &Db, sql: &str) -> String {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn scalar_number(path: &Path, sql: &str) -> i64 {
    Db::open_prakari(path, Clock::System)
        .unwrap()
        .conn()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn grant_recording(db: &Db) {
    let conn = db.conn();
    conn.execute(
        "INSERT INTO user (id, name) VALUES (?1, 'Recorder')",
        [RECORDER_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO role (id, name) VALUES (?1, 'Recorder')",
        [RECORDER_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
         VALUES (?1, ?1, ?1, '2000-01-01')",
        [RECORDER_ID],
    )
    .unwrap();
    for permission in [
        "chart.view",
        "chart.record",
        "import.run",
        "report.financial",
        "note.write",
        "note.sign",
    ] {
        conn.execute(
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            [RECORDER_ID, permission],
        )
        .unwrap();
    }
}

fn office() -> Office {
    office_at(Clock::System)
}

fn office_at(clock: Clock) -> Office {
    let directory = unique_temp_dir("export");
    let database = directory.join("office.sqlite");
    let share = directory.join("share");
    fs::create_dir(&share).unwrap();
    let mut db = Db::create_prakari_file(&database, clock).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let seeded_paths: Vec<String> = db
        .conn()
        .prepare("SELECT relative_path FROM document ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for relative_path in seeded_paths {
        let full = share.join(&relative_path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, demo::DEMO_RADIOGRAPH_BYTES).unwrap();
    }
    db.set_share_root(share.clone());
    grant_recording(&db);
    let chart_id = scalar_text(
        &db,
        "SELECT chart_id FROM procedure GROUP BY chart_id ORDER BY COUNT(*) DESC LIMIT 1",
    );
    let patient_id = scalar_text(
        &db,
        &format!("SELECT patient_id FROM chart WHERE id = '{chart_id}'"),
    );
    let procedure_id = scalar_text(
        &db,
        &format!("SELECT id FROM procedure WHERE chart_id = '{chart_id}' LIMIT 1"),
    );
    let folder = scalar_text(
        &db,
        &format!("SELECT document_folder FROM chart WHERE id = '{chart_id}'"),
    );
    fs::create_dir_all(share.join(&folder)).unwrap();
    let radiograph_path = format!("{folder}/{RADIOGRAPH_NAME}");
    let photo_path = format!("{folder}/{PHOTO_NAME}");
    fs::write(share.join(&radiograph_path), RADIOGRAPH_BYTES).unwrap();
    fs::write(share.join(&photo_path), PHOTO_BYTES).unwrap();
    let register = |key: &str, path: &str, kind: DocumentKind, teeth: &[&str], linked: bool| {
        register_document(
            &db,
            &CommandRequest {
                user_id: RECORDER_ID,
                idempotency_key: key,
                request_hash: key,
            },
            &NewDocument {
                chart_id: &chart_id,
                relative_path: path,
                kind,
                teeth,
                procedure_id: linked.then_some(procedure_id.as_str()),
                provider_id: None,
                acquired_on: linked.then(|| RADIOGRAPH_DATE.parse().unwrap()),
            },
        )
        .unwrap()
    };
    let radiograph_id = register(
        "radiograph",
        &radiograph_path,
        DocumentKind::Radiograph,
        &[TOOTH],
        true,
    );
    let photo_id = register("photo", &photo_path, DocumentKind::Photo, &[], false);
    let destination = directory.join("export");
    Office {
        clock,
        _directory: directory,
        database,
        share,
        destination,
        patient_id,
        chart_id,
        procedure_id,
        radiograph_id,
        photo_id,
        radiograph_path,
        photo_path,
    }
}

impl Office {
    fn export(&self) -> Result<export::ExportReport, AdminError> {
        export::export(
            &self.database,
            Some(&self.share),
            &self.destination,
            self.clock,
        )
    }

    fn export_after_changing_the_copy(&self, change: impl FnOnce(&Db)) -> export::ExportReport {
        export::export_after_copy(
            &self.database,
            Some(&self.share),
            &self.destination,
            self.clock,
            |copy| {
                change(&Db::open_prakari(copy, self.clock).unwrap());
                Ok(())
            },
        )
        .unwrap()
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.destination.join(name)).unwrap()
    }

    fn copy(&self) -> PathBuf {
        self.destination.join(export::DATABASE_FILE)
    }

    fn manifest_row(&self, id: &str) -> Vec<String> {
        self.manifest_rows()
            .into_iter()
            .find(|row| row[0] == id)
            .unwrap()
    }

    fn manifest_rows(&self) -> Vec<Vec<String>> {
        self.file(export::MANIFEST_FILE)
            .lines()
            .skip(1)
            .map(|line| line.split('\t').map(str::to_string).collect())
            .collect()
    }
}

fn missing_message(path: &str, id: &str) -> String {
    format!("document file missing: {path} (document {id})")
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn column(name: &str) -> usize {
    export::MANIFEST_HEADER
        .iter()
        .position(|header| *header == name)
        .unwrap()
}

fn section<'a>(dictionary: &'a str, table: &str) -> &'a str {
    dictionary
        .split("\n## ")
        .find(|section| section.starts_with(&format!("{table}\n")))
        .unwrap_or_else(|| panic!("no section for {table}"))
}

fn exported(office: &Office) -> Vec<String> {
    let mut arguments = vec!["export".to_string()];
    for (flag, value) in [
        ("--db", text(&office.database)),
        ("--to", text(&office.destination)),
        ("--share", text(&office.share)),
    ] {
        arguments.push(flag.to_string());
        arguments.push(value.to_string());
    }
    arguments
}

fn run_export(office: &Office) -> std::process::Output {
    let arguments = exported(office);
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    run_admin(&words)
}

fn raise_receivable_by_one_cent(db: &Db) {
    db.conn()
        .execute_batch(
            "DROP TRIGGER journal_line_no_update;
             CREATE TEMP TABLE pair AS
               SELECT line.id AS receivable_id,
                      (SELECT MIN(other.id) FROM journal_line other
                       WHERE other.entry_id = line.entry_id AND other.credit_cents > 0) AS credit_id
               FROM journal_line line JOIN account ON account.id = line.account_id
               WHERE account.role = 'accounts_receivable' AND line.debit_cents > 0
               ORDER BY line.id LIMIT 1;
             UPDATE journal_line SET debit_cents = debit_cents + 1
               WHERE id = (SELECT receivable_id FROM pair);
             UPDATE journal_line SET credit_cents = credit_cents + 1
               WHERE id = (SELECT credit_id FROM pair);",
        )
        .unwrap();
}

#[test]
fn export_writes_exactly_the_copy_dictionary_manifest_reconciliation_and_documents_folder() {
    let office = office();
    office.export().unwrap();
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
}

#[test]
fn exported_copy_holds_the_source_rows_and_has_no_journal_files_beside_it() {
    let office = office();
    office.export().unwrap();
    for table in [
        "patient",
        "procedure",
        "journal_line",
        "appointment",
        "document",
        "note",
    ] {
        let sql = format!("SELECT COUNT(*) FROM \"{table}\"");
        let source = scalar_number(&office.database, &sql);
        assert!(source > 0, "{table}");
        assert_eq!(scalar_number(&office.copy(), &sql), source, "{table}");
    }
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
}

#[test]
fn dictionary_lists_every_table_and_every_column_of_the_exported_copy() {
    let office = office();
    office.export().unwrap();
    let dictionary = office.file(export::DICTIONARY_FILE);
    let db = Db::open_prakari(office.copy(), Clock::System).unwrap();
    let mut statement = db
        .conn()
        .prepare(
            "SELECT m.name, p.name FROM sqlite_schema m, pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%'",
        )
        .unwrap();
    let pairs: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(pairs.len() > 500);
    for (table, column) in &pairs {
        assert!(
            section(&dictionary, table).contains(&format!("\n| {column} | ")),
            "{table}.{column} is not in the dictionary"
        );
    }
    let tables: BTreeSet<&str> = pairs.iter().map(|(table, _)| table.as_str()).collect();
    assert_eq!(dictionary.matches("\n## ").count(), tables.len());
}

#[test]
fn dictionary_states_type_nullability_key_and_reference_of_each_column() {
    let office = office();
    office.export().unwrap();
    let dictionary = office.file(export::DICTIONARY_FILE);
    let document = section(&dictionary, "document");
    let line = |name: &str| {
        document
            .lines()
            .find(|line| line.starts_with(&format!("| {name} | ")))
            .unwrap()
            .to_string()
    };
    assert_eq!(line("id"), "| id | TEXT | NOT NULL | PK |  |");
    assert_eq!(
        line("chart_id"),
        "| chart_id | TEXT | NOT NULL |  | chart.id |"
    );
    assert_eq!(
        line("procedure_id"),
        "| procedure_id | TEXT | null |  | procedure.id |"
    );
    assert_eq!(
        line("relative_path"),
        "| relative_path | TEXT | NOT NULL | unique |  |"
    );
    assert_eq!(line("acquired_on"), "| acquired_on | TEXT | null |  |  |");
    assert!(document.contains(
        "CHECK (kind IN ('radiograph', 'photo', 'scan', 'form', 'perio_chart', 'narrative', 'insurance_card', 'cbct', 'other'))"
    ));
    let versions = section(&dictionary, "treatment_plan_version");
    assert!(versions.contains("Unique together: plan_id, version_number"));
    assert!(
        section(&dictionary, "role_permission").contains("| role_id | TEXT | NOT NULL | PK 1 |")
    );
}

#[test]
fn dictionary_covers_each_record_set_of_the_complete_export() {
    let office = office();
    office.export().unwrap();
    let dictionary = office.file(export::DICTIONARY_FILE);
    for table in [
        "patient",
        "person",
        "responsible_party",
        "coverage",
        "insurance_plan",
        "appointment",
        "treatment_plan",
        "procedure",
        "anatomical_target",
        "note",
        "perio_exam",
        "allergy",
        "medication",
        "problem",
        "journal_line",
        "receipt",
        "refund",
        "recoupment",
        "document",
        "chart_event",
        "form_signature",
        "prescription",
        "outgoing_referral",
        "incoming_referral",
        "coverage_document",
        "waitlist_entry",
        "imported_claim",
    ] {
        assert!(
            dictionary.contains(&format!("\n## {table}\n")),
            "{table} missing from the dictionary"
        );
    }
    let consents = section(&dictionary, "form_signature");
    for column_name in [
        "form_type",
        "status",
        "signer_name",
        "signer_person_id",
        "signed_on",
        "filed_at",
        "filed_from",
        "document_id",
        "refusal_reason",
    ] {
        assert!(
            consents.contains(&format!("\n| {column_name} | ")),
            "{column_name} missing from form_signature dictionary section"
        );
    }
    for consent_kind in [
        "hipaa_acknowledgment",
        "financial_policy",
        "treatment_consent",
    ] {
        assert!(
            consents.contains(consent_kind),
            "{consent_kind} missing from form_signature CHECK clause"
        );
    }
}

#[test]
fn manifest_has_one_row_per_stored_document_with_the_fields_of_the_registration() {
    let office = office();
    office.export().unwrap();
    assert_eq!(office.manifest_rows().len(), 3);
    assert_eq!(
        office.file(export::MANIFEST_FILE).lines().next().unwrap(),
        export::MANIFEST_HEADER.join("\t")
    );
    let radiograph = office.manifest_row(&office.radiograph_id);
    let expected = [
        ("patient_id", office.patient_id.clone()),
        ("chart_id", office.chart_id.clone()),
        ("kind", "radiograph".to_string()),
        ("status", "registered".to_string()),
        ("file_name", RADIOGRAPH_NAME.to_string()),
        ("relative_path", office.radiograph_path.clone()),
        ("bytes", RADIOGRAPH_BYTES.len().to_string()),
        ("sha256", sha256_hex(RADIOGRAPH_BYTES)),
        ("recorded_sha256", sha256_hex(RADIOGRAPH_BYTES)),
        ("file", "present".to_string()),
        ("teeth", format!("[\"{TOOTH}\"]")),
        ("procedure_id", office.procedure_id.clone()),
        ("acquired_on", RADIOGRAPH_DATE.to_string()),
        ("media_type", "text/plain".to_string()),
    ];
    for (name, value) in expected {
        assert_eq!(radiograph[column(name)], value, "{name}");
    }
    let photo = office.manifest_row(&office.photo_id);
    assert_eq!(photo[column("kind")], "photo");
    assert_eq!(photo[column("file_name")], PHOTO_NAME);
    assert_eq!(photo[column("bytes")], PHOTO_BYTES.len().to_string());
    assert_eq!(photo[column("sha256")], sha256_hex(PHOTO_BYTES));
    assert_eq!(photo[column("procedure_id")], "");
    assert_eq!(photo[column("acquired_on")], "");
}

#[test]
fn document_files_are_copied_byte_for_byte_beside_the_manifest() {
    let office = office();
    office.export().unwrap();
    let folder = office.destination.join(export::DOCUMENTS_FOLDER);
    assert_eq!(
        fs::read(folder.join(&office.radiograph_path)).unwrap(),
        RADIOGRAPH_BYTES
    );
    assert_eq!(
        fs::read(folder.join(&office.photo_path)).unwrap(),
        PHOTO_BYTES
    );
}

#[test]
fn a_missing_document_file_is_a_problem_recorded_as_missing_in_the_manifest_and_the_report() {
    let office = office();
    fs::remove_file(office.share.join(&office.photo_path)).unwrap();
    let report = office.export().unwrap();
    let message = missing_message(&office.photo_path, &office.photo_id);
    assert_eq!(report.problems(), std::slice::from_ref(&message));
    let photo = office.manifest_row(&office.photo_id);
    assert_eq!(photo[column("file")], "missing");
    assert_eq!(photo[column("bytes")], "");
    assert_eq!(photo[column("sha256")], "");
    assert_eq!(photo[column("recorded_sha256")], sha256_hex(PHOTO_BYTES));
    assert_eq!(
        office.manifest_row(&office.radiograph_id)[column("file")],
        "present"
    );
    assert!(
        office
            .destination
            .join(export::DOCUMENTS_FOLDER)
            .join(&office.radiograph_path)
            .exists()
    );
    assert!(
        office
            .file(export::RECONCILIATION_FILE)
            .contains(&format!("PROBLEM: {message}"))
    );
}

#[test]
fn the_command_exits_non_zero_naming_the_missing_document_file_and_still_writes_the_export() {
    let office = office();
    fs::remove_file(office.share.join(&office.photo_path)).unwrap();
    let output = run_export(&office);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains(&missing_message(&office.photo_path, &office.photo_id)),
        "{stderr}"
    );
    assert!(!stderr.contains(&office.radiograph_path));
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
}

#[test]
fn the_command_exits_zero_and_summarises_the_export_when_everything_reconciles() {
    let office = office();
    let output = run_export(&office);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let patients = scalar_number(&office.database, "SELECT COUNT(*) FROM patient");
    let lines = scalar_number(&office.database, "SELECT COUNT(*) FROM journal_line");
    let receivable = scalar_number(&office.database, RECEIVABLE_SQL);
    assert_eq!(
        stdout.trim_end(),
        format!(
            "exported {patients} patients, 3 documents and {lines} ledger lines to {}; accounts receivable {receivable} cents in the copy",
            office.destination.display()
        )
    );
}

#[test]
fn a_document_file_that_differs_from_its_registered_checksum_is_a_problem() {
    let office = office();
    fs::write(
        office.share.join(&office.photo_path),
        b"changed since registration",
    )
    .unwrap();
    let report = office.export().unwrap();
    let photo = report
        .documents
        .iter()
        .find(|row| row.id == office.photo_id)
        .unwrap();
    assert_eq!(photo.state, FileState::ChecksumDiffers);
    assert_eq!(
        report.problems(),
        [format!(
            "document file differs from its registered checksum: {} (document {})",
            office.photo_path, office.photo_id
        )]
    );
    assert_eq!(
        office.manifest_row(&office.photo_id)[column("file")],
        "checksum_differs"
    );
}

#[test]
fn without_a_share_folder_every_document_is_recorded_missing() {
    let office = office();
    let report =
        export::export(&office.database, None, &office.destination, Clock::System).unwrap();
    assert_eq!(report.problems().len(), 3);
    assert!(
        office
            .manifest_rows()
            .iter()
            .all(|row| row[column("file")] == "missing")
    );
}

#[test]
fn a_folder_that_is_not_empty_is_refused_and_left_as_it_was() {
    let office = office();
    fs::create_dir(&office.destination).unwrap();
    fs::write(office.destination.join("keep.txt"), b"mine").unwrap();
    let failure = office.export().unwrap_err();
    assert_eq!(
        failure,
        AdminError::Failed(format!(
            "{} is not empty; export into a new or empty folder",
            office.destination.display()
        ))
    );
    assert_eq!(names_in(&office.destination), ["keep.txt"]);
    assert_eq!(office.file("keep.txt"), "mine");
}

#[test]
fn an_empty_existing_folder_is_accepted() {
    let office = office();
    fs::create_dir(&office.destination).unwrap();
    office.export().unwrap();
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
}

#[test]
fn reconciliation_matches_patients_documents_ledger_and_accounts_receivable() {
    let office = office();
    let report = office.export().unwrap();
    assert!(report.problems().is_empty());
    let receivable = scalar_number(&office.database, RECEIVABLE_SQL);
    assert!(receivable > 0);
    let figure = |label: &str| report.reconciliation.figure(label).unwrap().clone();
    assert_eq!(figure(export::RECEIVABLE).source, receivable);
    assert_eq!(figure(export::RECEIVABLE).copy, receivable);
    let patients = scalar_number(&office.database, "SELECT COUNT(*) FROM patient");
    assert_eq!(figure(export::PATIENTS).source, patients);
    assert_eq!(figure(export::PATIENTS).copy, patients);
    assert_eq!(figure(export::DOCUMENTS).source, 3);
    assert_eq!(figure(export::DOCUMENTS).copy, 3);
    let lines = scalar_number(&office.database, "SELECT COUNT(*) FROM journal_line");
    assert_eq!(figure(export::LEDGER_LINES).source, lines);
    assert_eq!(figure(export::LEDGER_LINES).copy, lines);
    let debits = scalar_number(
        &office.database,
        "SELECT SUM(debit_cents) FROM journal_line",
    );
    assert_eq!(figure(export::DEBITS).copy, debits);
    let text = office.file(export::RECONCILIATION_FILE);
    assert!(text.starts_with("Reconciliation of the export: PASS\n"));
    assert!(text.contains(&format!(
        "{:<48} {:>16} {:>16}  match",
        export::RECEIVABLE,
        receivable,
        receivable
    )));
    assert!(!text.contains("DIFFERS"));
}

#[test]
fn reconciliation_counts_the_rows_of_every_table_of_the_source() {
    let office = office();
    let report = office.export().unwrap();
    let tables = scalar_number(
        &office.database,
        "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    );
    let counted = report
        .reconciliation
        .figures
        .iter()
        .filter(|figure| figure.label.starts_with("rows in "))
        .count() as i64;
    assert_eq!(counted, tables);
    let procedures = report.reconciliation.figure("rows in procedure").unwrap();
    assert_eq!(
        procedures.source,
        scalar_number(&office.database, "SELECT COUNT(*) FROM \"procedure\"")
    );
}

#[test]
fn a_copy_whose_accounts_receivable_total_differs_is_a_problem_stated_in_the_report() {
    let office = office();
    let source = scalar_number(&office.database, RECEIVABLE_SQL);
    let debits = scalar_number(
        &office.database,
        "SELECT SUM(debit_cents) FROM journal_line",
    );
    let report = office.export_after_changing_the_copy(raise_receivable_by_one_cent);
    assert_eq!(
        report.problems(),
        [
            format!(
                "ledger debits (cents) differs: source {debits}, copy {}",
                debits + 1
            ),
            format!(
                "ledger credits (cents) differs: source {debits}, copy {}",
                debits + 1
            ),
            format!(
                "accounts receivable (cents) differs: source {source}, copy {}",
                source + 1
            ),
            format!(
                "accounts receivable, A/R report (cents) differs: source {source}, copy {}",
                source + 1
            ),
            format!(
                "accounts receivable does not tie: the copy's ledger {} less the source's A/R report {source} is 1 cents, the exceptions are 0 cents",
                source + 1
            ),
        ]
    );
    let text = office.file(export::RECONCILIATION_FILE);
    assert!(text.starts_with("Reconciliation of the export: FAIL\n"));
    assert!(text.contains(&format!(
        "{:<48} {:>16} {:>16}  DIFFERS",
        export::RECEIVABLE,
        source,
        source + 1
    )));
}

#[test]
fn a_report_with_a_difference_ends_the_command_in_failure_naming_it() {
    let office = office();
    let source = scalar_number(&office.database, RECEIVABLE_SQL);
    let report = office.export_after_changing_the_copy(raise_receivable_by_one_cent);
    let AdminError::Failed(message) = report.outcome().unwrap_err() else {
        panic!("a difference must fail the command");
    };
    assert!(message.contains(&format!(
        "accounts receivable (cents) differs: source {source}, copy {}",
        source + 1
    )));
}

#[test]
fn a_reconciled_report_ends_the_command_in_success() {
    let office = office();
    let report = office.export().unwrap();
    assert_eq!(report.outcome(), Ok(report.summary()));
}

#[test]
fn a_difference_in_one_table_row_count_is_reported_by_table_name() {
    let office = office();
    let source = scalar_number(&office.database, "SELECT COUNT(*) FROM recall_trigger_code");
    assert!(source > 0);
    let report = office.export_after_changing_the_copy(|db| {
        db.conn()
            .execute("DELETE FROM recall_trigger_code", [])
            .unwrap();
    });
    assert_eq!(
        report.problems(),
        [format!(
            "rows in recall_trigger_code differs: source {source}, copy 0"
        )]
    );
}

#[test]
fn export_parses_its_flags_and_needs_no_password_or_admin_channel() {
    let words =
        |list: &[&str]| -> Vec<String> { list.iter().map(|word| word.to_string()).collect() };
    let command = admin::parse(words(&[
        "export", "--db", "a.sqlite", "--to", "out", "--share", "docs",
    ]))
    .unwrap();
    assert_eq!(
        command,
        Command::Export {
            database: PathBuf::from("a.sqlite"),
            to: PathBuf::from("out"),
            share: Some(PathBuf::from("docs")),
        }
    );
    assert!(!command.is_write());
    assert!(!command.needs_password());
    assert_eq!(admin::parse(command.to_arguments()).unwrap(), command);
    let without_share =
        admin::parse(words(&["export", "--db", "a.sqlite", "--to", "out"])).unwrap();
    assert_eq!(
        without_share,
        Command::Export {
            database: PathBuf::from("a.sqlite"),
            to: PathBuf::from("out"),
            share: None,
        }
    );
    assert_eq!(
        admin::parse(words(&["export", "--db", "a.sqlite"])).unwrap_err(),
        AdminError::MissingArgument("--to")
    );
}

#[test]
fn usage_text_documents_the_export_command() {
    assert!(admin::USAGE.contains(
        "prakari-admin export --db <file> --to <new or empty folder> [--share <document folder>]"
    ));
}

#[test]
fn exported_images_keep_their_patient_tooth_date_and_procedure_code() {
    let office = office();
    office.export().unwrap();
    let row = office.manifest_row(&office.radiograph_id);
    let db = Db::open_prakari(office.copy(), Clock::System).unwrap();
    let (code, patient): (String, String) = db
        .conn()
        .query_row(
            "SELECT procedurecode.code, chart.patient_id FROM procedure \
             JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
             JOIN chart ON chart.id = procedure.chart_id WHERE procedure.id = ?1",
            [&row[column("procedure_id")]],
            |found| Ok((found.get(0)?, found.get(1)?)),
        )
        .unwrap();
    assert_eq!(patient, office.patient_id);
    assert_eq!(patient, row[column("patient_id")]);
    assert!(!code.is_empty());
    assert_eq!(row[column("teeth")], format!("[\"{TOOTH}\"]"));
    assert_eq!(row[column("acquired_on")], RADIOGRAPH_DATE);
}

#[test]
fn clinical_notes_keep_their_author_and_time_in_the_exported_copy() {
    let office = office();
    office.export().unwrap();
    let db = Db::open_prakari(office.copy(), Clock::System).unwrap();
    let notes: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM note", [], |row| row.get(0))
        .unwrap();
    assert!(notes > 0);
    let unattributed: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM note \
             LEFT JOIN chart_event ON chart_event.id = note.revision_event_id \
             LEFT JOIN user ON user.id = chart_event.user_id \
             WHERE user.name IS NULL OR chart_event.recorded_at = ''",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unattributed, 0);
}

fn journal_mode_bytes(path: &Path) -> [u8; 2] {
    let header = fs::read(path).unwrap();
    [header[18], header[19]]
}

fn digest(path: &Path) -> String {
    sha256_hex(&fs::read(path).unwrap())
}

fn names_with_export(mut names: Vec<String>) -> Vec<String> {
    names.push("export".to_string());
    names.sort();
    names
}

fn rollback_mode_copy_of(office: &Office) -> PathBuf {
    let copy = office.database.with_file_name("rollback.sqlite");
    prakari::backup::backup(&office.database, &copy, Clock::System.now()).unwrap();
    assert_eq!(journal_mode_bytes(&copy), [1, 1]);
    copy
}

#[test]
fn a_rollback_mode_source_is_left_byte_for_byte_and_file_for_file_as_it_was() {
    let office = office();
    let source = rollback_mode_copy_of(&office);
    let folder = source.parent().unwrap();
    let names_before = names_in(folder);
    let digest_before = digest(&source);
    export::export(
        &source,
        Some(&office.share),
        &office.destination,
        Clock::System,
    )
    .unwrap();
    assert_eq!(digest(&source), digest_before);
    assert_eq!(names_in(folder), names_with_export(names_before));
    assert_eq!(journal_mode_bytes(&source), [1, 1]);
}

#[test]
fn a_wal_mode_source_with_its_wal_files_beside_it_is_left_as_it_was() {
    let office = office();
    let live = Db::open_prakari(&office.database, Clock::System).unwrap();
    live.conn()
        .execute("UPDATE practice SET name = name || ' '", [])
        .unwrap();
    let wal = office.database.with_file_name("office.sqlite-wal");
    assert!(wal.exists());
    assert_eq!(journal_mode_bytes(&office.database), [2, 2]);
    let folder = office.database.parent().unwrap();
    let names_before = names_in(folder);
    let digests_before = (digest(&office.database), digest(&wal));
    office.export().unwrap();
    assert_eq!(names_in(folder), names_with_export(names_before));
    assert_eq!((digest(&office.database), digest(&wal)), digests_before);
}

#[test]
fn a_source_at_another_schema_version_is_refused_before_anything_is_written() {
    let office = office();
    Db::open(&office.database, Clock::System)
        .unwrap()
        .conn()
        .execute_batch("PRAGMA user_version = 9999")
        .unwrap();
    let AdminError::Failed(message) = office.export().unwrap_err() else {
        panic!("expected a refusal");
    };
    assert!(message.contains("9999"), "{message}");
    assert!(!office.destination.exists());
}

#[test]
fn the_delivered_copy_is_one_rollback_journal_file_that_answers_a_read_only_query() {
    let office = office();
    office.export().unwrap();
    assert_eq!(journal_mode_bytes(&office.copy()), [1, 1]);
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
    let patients = Db::open_prakari_for_reading(office.copy(), Clock::System)
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM patient", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap();
    assert_eq!(
        patients,
        scalar_number(&office.database, "SELECT COUNT(*) FROM patient")
    );
    assert_eq!(journal_mode_bytes(&office.copy()), [1, 1]);
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
}

fn point_documents_at(db: &Db, targets: [(&str, &str); 2]) {
    db.conn()
        .execute_batch(
            "DROP TRIGGER document_identity_never_changes; PRAGMA ignore_check_constraints = ON",
        )
        .unwrap();
    for (id, path) in targets {
        db.conn()
            .execute(
                "UPDATE document SET relative_path = ?1 WHERE id = ?2",
                [path, id],
            )
            .unwrap();
    }
}

#[test]
fn a_document_path_leaving_the_folder_is_reported_unsafe_and_nothing_outside_is_touched() {
    let office = office();
    let outside = office.share.with_file_name("secret.txt");
    fs::write(&outside, b"not a document").unwrap();
    let parent = outside.parent().unwrap().to_path_buf();
    let names_before = names_in(&parent);
    let (radiograph, photo) = (office.radiograph_id.clone(), office.photo_id.clone());
    let report = office.export_after_changing_the_copy(|db| {
        point_documents_at(
            db,
            [
                (&radiograph, "../secret.txt"),
                (&photo, "x/../../secret.txt"),
            ],
        );
    });
    assert_eq!(
        report.problems(),
        [
            format!("unsafe path, not read: ../secret.txt (document {radiograph})"),
            format!("unsafe path, not read: x/../../secret.txt (document {photo})"),
        ]
    );
    let exported_docs = office.destination.join(export::DOCUMENTS_FOLDER);
    assert!(!exported_docs.join(&office.radiograph_path).exists());
    assert!(!exported_docs.join(&office.photo_path).exists());
    assert!(!exported_docs.join("secret.txt").exists());
    assert_eq!(names_in(&parent), names_with_export(names_before));
    assert_eq!(fs::read(&outside).unwrap(), b"not a document");
    assert_eq!(
        office.manifest_row(&radiograph)[column("file")],
        "unsafe_path"
    );
    assert_eq!(office.manifest_row(&photo)[column("file")], "unsafe_path");
}

#[test]
fn an_absolute_document_path_is_reported_unsafe_while_the_other_document_is_copied() {
    let office = office();
    let (radiograph, photo) = (office.radiograph_id.clone(), office.photo_id.clone());
    let absolute = office.share.join(&office.photo_path).display().to_string();
    let report = office.export_after_changing_the_copy(|db| {
        point_documents_at(
            db,
            [(&radiograph, &office.radiograph_path), (&photo, &absolute)],
        );
    });
    assert_eq!(
        report.problems(),
        [format!(
            "unsafe path, not read: {absolute} (document {photo})"
        )]
    );
    assert_eq!(office.manifest_row(&radiograph)[column("file")], "present");
}

#[test]
fn a_document_that_cannot_be_copied_is_listed_and_the_rest_of_the_export_is_still_written() {
    let office = office();
    let report = export::export_after_copy(
        &office.database,
        Some(&office.share),
        &office.destination,
        Clock::System,
        |copy| {
            fs::write(copy.with_file_name(export::DOCUMENTS_FOLDER), b"in the way").unwrap();
            Ok(())
        },
    )
    .unwrap();
    let problems = report.problems();
    assert_eq!(problems.len(), 3);
    for (path, id) in [
        (&office.radiograph_path, &office.radiograph_id),
        (&office.photo_path, &office.photo_id),
    ] {
        let prefix = format!("document file could not be copied: {path} (document {id}): ");
        assert!(
            problems.iter().any(|problem| problem.starts_with(&prefix)),
            "{problems:?}"
        );
    }
    assert_eq!(
        office.manifest_row(&office.photo_id)[column("file")],
        "not_copied"
    );
    assert!(
        office
            .file(export::DICTIONARY_FILE)
            .starts_with("# Data dictionary")
    );
    assert!(
        office
            .file(export::RECONCILIATION_FILE)
            .starts_with("Reconciliation of the export: FAIL\n")
    );
    assert!(report.outcome().is_err());
}

const OFFICE_CHART_REASON: &str = "not on an office chart (imported chart or none)";
const NO_PERSON_REASON: &str = "no responsible person";
const AFTER_EXPORT_DAY_REASON: &str = "dated after the export day";
const NO_REASON: &str = "matching no reason";
const EXCEPTIONS_HEADER: &str = "Exceptions (accounts receivable lines the A/R report leaves out):";
const OTHER_PRACTICE: &str = "01JD00000000000000000PRAC02";
const EXPORT_DAY: &str = "2026-11-19";
const DAY_AFTER_EXPORT_DAY: &str = "2026-11-20";
const ORDINARY_DAY: &str = "2026-11-02";
const LATER_DAY: &str = "2026-12-24";

#[derive(Clone, Copy)]
enum Payer<'a> {
    Patient,
    Person(&'a str),
    Nobody,
}

struct ReceivableLine<'a> {
    key: &'a str,
    chart_id: Option<&'a str>,
    payer: Payer<'a>,
    occurred_on: &'a str,
    cents: i64,
}

impl<'a> ReceivableLine<'a> {
    fn on_chart(key: &'a str, chart_id: &'a str, occurred_on: &'a str, cents: i64) -> Self {
        ReceivableLine {
            key,
            chart_id: Some(chart_id),
            payer: Payer::Patient,
            occurred_on,
            cents,
        }
    }

    fn without_person(self) -> Self {
        ReceivableLine {
            payer: Payer::Nobody,
            ..self
        }
    }

    fn paid_by(self, person_id: &'a str) -> Self {
        ReceivableLine {
            payer: Payer::Person(person_id),
            ..self
        }
    }

    fn without_chart(self) -> Self {
        ReceivableLine {
            chart_id: None,
            ..self
        }
    }
}

fn writable(office: &Office) -> Db {
    Db::open_prakari(&office.database, office.clock).unwrap()
}

fn account_of(db: &Db, role: &str) -> String {
    scalar_text(
        db,
        &format!("SELECT id FROM account WHERE role = '{role}' ORDER BY id LIMIT 1"),
    )
}

fn post_receivable_line(db: &Db, office: &Office, line: &ReceivableLine) -> i64 {
    let practice = scalar_text(db, "SELECT id FROM practice");
    let office_id = scalar_text(db, "SELECT id FROM office ORDER BY id LIMIT 1");
    let person = match line.payer {
        Payer::Patient => Some(scalar_text(
            db,
            &format!(
                "SELECT person_id FROM patient WHERE id = '{}'",
                office.patient_id
            ),
        )),
        Payer::Person(person_id) => Some(person_id.to_string()),
        Payer::Nobody => None,
    };
    let conn = db.conn();
    conn.execute(
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post', ?1, ?1, '', '2026-11-19T12:00:00.000Z')",
        [line.key, RECORDER_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id) \
         VALUES (?1, ?2, ?3, '2026-11-19T12:00:00.000Z', ?4, 2, ?1)",
        [line.key, &practice, line.occurred_on, RECORDER_ID],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO journal_line (entry_id, account_id, office_id, chart_id, responsible_person_id, debit_cents, credit_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
        (
            line.key,
            account_of(db, "accounts_receivable"),
            &office_id,
            line.chart_id,
            person,
            line.cents,
        ),
    )
    .unwrap();
    let id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents) \
         VALUES (?1, ?2, ?3, 0, ?4)",
        (
            line.key,
            account_of(db, "production"),
            &office_id,
            line.cents,
        ),
    )
    .unwrap();
    id
}

fn imported_chart_of(db: &Db, office: &Office) -> String {
    imports::import_external_chart(
        db,
        &CommandRequest {
            user_id: RECORDER_ID,
            idempotency_key: "elsewhere",
            request_hash: "elsewhere",
        },
        &ExternalChart {
            patient_id: &office.patient_id,
            source: "fixture",
            external_id: "elsewhere",
            name: "Elsewhere",
            facts: &[],
        },
    )
    .unwrap()
}

fn exception_line(reason: &str, lines: usize, cents: i64) -> String {
    format!("  {reason}: lines {lines}, cents {cents}")
}

fn figure_pair(report: &export::ExportReport, label: &str) -> (i64, i64) {
    let figure = report.reconciliation.figure(label).unwrap();
    (figure.source, figure.copy)
}

fn exceptions_block(office: &Office) -> Vec<String> {
    let text = office.file(export::RECONCILIATION_FILE);
    let mut lines = text.lines();
    let header = lines
        .by_ref()
        .find(|line| line.starts_with("Exceptions ("))
        .unwrap();
    let mut block = vec![header.to_string()];
    block.extend(
        lines
            .take_while(|line| line.starts_with("  "))
            .map(str::to_string),
    );
    block
}

fn audited_receivable_total(db: &Db, as_of: NaiveDate) -> i64 {
    let practice = scalar_text(db, "SELECT id FROM practice");
    reports::accounts_receivable_by_responsible(
        db,
        &Reader {
            user_id: RECORDER_ID,
        },
        &ReportScope {
            practice_id: &practice,
            as_of,
            office_id: None,
        },
    )
    .unwrap()
    .iter()
    .map(|person| person.receivable.total_cents)
    .sum()
}

fn export_day_of(db: &Db) -> NaiveDate {
    let practice = scalar_text(db, "SELECT id FROM practice");
    prakari::local_time::practice_today(db, &practice).unwrap()
}

#[test]
fn accounts_receivable_lines_the_report_leaves_out_are_each_listed_under_their_own_reason_and_the_export_passes()
 {
    let office = office_at(utc_clock(19, 14, 0));
    let db = writable(&office);
    let imported = imported_chart_of(&db, &office);
    let chart = office.chart_id.clone();
    for line in [
        ReceivableLine::on_chart("on-imported-chart", &imported, ORDINARY_DAY, 1234),
        ReceivableLine::on_chart("no-person", &chart, ORDINARY_DAY, 567).without_person(),
        ReceivableLine::on_chart("after-export-day", &chart, LATER_DAY, 89),
    ] {
        post_receivable_line(&db, &office, &line);
    }
    drop(db);
    let report = office.export().unwrap();
    assert_eq!(report.problems(), Vec::<String>::new());
    assert!(
        office
            .file(export::RECONCILIATION_FILE)
            .starts_with("Reconciliation of the export: PASS\n")
    );
    assert_eq!(
        exceptions_block(&office),
        [
            EXCEPTIONS_HEADER.to_string(),
            exception_line(OFFICE_CHART_REASON, 1, 1234),
            exception_line(NO_PERSON_REASON, 1, 567),
            exception_line(AFTER_EXPORT_DAY_REASON, 1, 89),
        ]
    );
    let (report_on_source, report_on_copy) = figure_pair(&report, export::RECEIVABLE_REPORT);
    let (_, ledger_on_copy) = figure_pair(&report, export::RECEIVABLE);
    assert_eq!(report_on_source, report_on_copy);
    assert_eq!(ledger_on_copy - report_on_source, 1234 + 567 + 89);
    assert!(report.outcome().is_ok());
}

#[test]
fn a_line_that_matches_two_reasons_is_listed_under_the_first_of_the_three() {
    let office = office_at(utc_clock(19, 14, 0));
    let db = writable(&office);
    let imported = imported_chart_of(&db, &office);
    let chart = office.chart_id.clone();
    for line in [
        ReceivableLine::on_chart("imported-and-later", &imported, LATER_DAY, 4001),
        ReceivableLine::on_chart("no-person-and-later", &chart, LATER_DAY, 7003).without_person(),
        ReceivableLine::on_chart("imported-and-no-person", &imported, ORDINARY_DAY, 100_005)
            .without_person(),
        ReceivableLine::on_chart("no-chart-and-later", &chart, LATER_DAY, 20_011).without_chart(),
    ] {
        post_receivable_line(&db, &office, &line);
    }
    drop(db);
    let report = office.export().unwrap();
    assert_eq!(report.problems(), Vec::<String>::new());
    assert_eq!(
        exceptions_block(&office),
        [
            EXCEPTIONS_HEADER.to_string(),
            exception_line(OFFICE_CHART_REASON, 3, 4001 + 100_005 + 20_011),
            exception_line(NO_PERSON_REASON, 1, 7003),
        ]
    );
}

#[test]
fn a_line_no_reason_explains_is_a_problem_naming_its_id_and_ends_the_command_in_failure() {
    let office = office_at(utc_clock(19, 14, 0));
    let db = writable(&office);
    let chart = office.chart_id.clone();
    let id = post_receivable_line(
        &db,
        &office,
        &ReceivableLine::on_chart("moved-away", &chart, ORDINARY_DAY, 31_337),
    );
    drop(db);
    let ledger = scalar_number(&office.database, RECEIVABLE_SQL);
    let report = office.export_after_changing_the_copy(|db| {
        db.conn()
            .execute_batch(
                "DROP TRIGGER practice_singleton_insert; DROP TRIGGER journal_entry_no_update;",
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Other practice', 'America/Chicago')",
                [OTHER_PRACTICE],
            )
            .unwrap();
        db.conn()
            .execute(
                "UPDATE journal_entry SET practice_id = ?1 WHERE id = 'moved-away'",
                [OTHER_PRACTICE],
            )
            .unwrap();
    });
    let problem = format!("accounts receivable line {id} in the copy matches no exception reason");
    let expected = [
        "rows in practice differs: source 1, copy 2".to_string(),
        format!(
            "accounts receivable, A/R report (cents) differs: source {ledger}, copy {}",
            ledger - 31_337
        ),
        problem.clone(),
        format!(
            "accounts receivable does not tie: the copy's ledger {ledger} less the source's A/R report {ledger} is 0 cents, the exceptions are 31337 cents"
        ),
    ];
    assert_eq!(report.problems(), expected);
    let AdminError::Failed(message) = report.outcome().unwrap_err() else {
        panic!("a line no reason explains must fail the command");
    };
    assert!(message.ends_with(&expected.join("\n")), "{message}");
    let lines: Vec<String> = office
        .file(export::RECONCILIATION_FILE)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines[0], "Reconciliation of the export: FAIL");
    let listed: Vec<String> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("PROBLEM: "))
        .map(str::to_string)
        .collect();
    assert_eq!(listed, expected);
    assert_eq!(
        exceptions_block(&office),
        [
            EXCEPTIONS_HEADER.to_string(),
            exception_line(NO_REASON, 1, 31_337)
        ]
    );
}

#[test]
fn an_accounts_receivable_line_of_the_report_that_is_missing_from_the_copy_is_a_problem_naming_its_id()
 {
    let office = office_at(utc_clock(19, 14, 0));
    let db = writable(&office);
    let chart = office.chart_id.clone();
    let id = post_receivable_line(
        &db,
        &office,
        &ReceivableLine::on_chart("lost-in-copy", &chart, ORDINARY_DAY, 4242),
    );
    drop(db);
    let report = office.export_after_changing_the_copy(|db| {
        db.conn()
            .execute_batch(
                "DROP TRIGGER journal_line_no_delete; DROP TRIGGER journal_entry_no_delete;
                 DELETE FROM journal_line WHERE entry_id = 'lost-in-copy';
                 DELETE FROM journal_entry WHERE id = 'lost-in-copy';",
            )
            .unwrap();
    });
    assert!(report.problems().contains(&format!(
        "accounts receivable line {id} of the A/R report is missing from the copy"
    )));
    assert!(report.outcome().is_err());
}

#[test]
fn with_no_exceptions_the_block_says_none_and_the_report_figure_equals_the_ledger_sum() {
    let office = office();
    let report = office.export().unwrap();
    assert_eq!(
        exceptions_block(&office),
        [format!("{EXCEPTIONS_HEADER} none")]
    );
    let raw = scalar_number(&office.database, RECEIVABLE_SQL);
    assert!(raw > 0);
    assert_eq!(figure_pair(&report, export::RECEIVABLE_REPORT), (raw, raw));
}

#[test]
fn the_report_runs_to_the_practice_local_day_of_the_export_not_the_utc_day() {
    let instant = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 20, 3, 30, 0)
        .unwrap();
    let office = office_at(Clock::Fixed(instant));
    let db = writable(&office);
    assert_eq!(
        scalar_text(&db, "SELECT timezone FROM practice"),
        "America/Chicago"
    );
    let before = scalar_number(&office.database, RECEIVABLE_SQL);
    let chart = office.chart_id.clone();
    for line in [
        ReceivableLine::on_chart("on-export-day", &chart, EXPORT_DAY, 2222),
        ReceivableLine::on_chart("day-after", &chart, DAY_AFTER_EXPORT_DAY, 333),
    ] {
        post_receivable_line(&db, &office, &line);
    }
    drop(db);
    let report = office.export().unwrap();
    assert_eq!(report.problems(), Vec::<String>::new());
    assert_eq!(
        exceptions_block(&office),
        [
            EXCEPTIONS_HEADER.to_string(),
            exception_line(AFTER_EXPORT_DAY_REASON, 1, 333)
        ]
    );
    assert_eq!(
        figure_pair(&report, export::RECEIVABLE_REPORT),
        (before + 2222, before + 2222)
    );
}

#[test]
fn the_audited_report_and_the_export_figure_read_the_same_lines() {
    let office = office_at(utc_clock(19, 14, 0));
    let db = writable(&office);
    let imported = imported_chart_of(&db, &office);
    let chart = office.chart_id.clone();
    for line in [
        ReceivableLine::on_chart("on-imported-chart", &imported, ORDINARY_DAY, 1234),
        ReceivableLine::on_chart("no-person", &chart, ORDINARY_DAY, 567).without_person(),
        ReceivableLine::on_chart("after-export-day", &chart, LATER_DAY, 89),
        ReceivableLine::on_chart("counted", &chart, ORDINARY_DAY, 40_001),
    ] {
        post_receivable_line(&db, &office, &line);
    }
    let audited = audited_receivable_total(&db, export_day_of(&db));
    drop(db);
    let report = office.export().unwrap();
    let (report_on_source, _) = figure_pair(&report, export::RECEIVABLE_REPORT);
    assert_eq!(report_on_source, audited);
    let (ledger, _) = figure_pair(&report, export::RECEIVABLE);
    assert_eq!(ledger - audited, 1234 + 567 + 89);
}

type NoteEvent = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn recorder_request(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: RECORDER_ID,
        idempotency_key: key,
        request_hash: key,
    }
}

fn utc_clock(day: u32, hour: u32, minute: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 11, day, hour, minute, 0)
            .unwrap(),
    )
}

fn copy_of(office: &Office) -> Db {
    Db::open_prakari_for_reading(office.copy(), Clock::System).unwrap()
}

#[test]
fn medications_and_problems_arrive_in_the_copy_with_their_values() {
    let office = office();
    let db = writable(&office);
    history::record_medication(
        &db,
        &recorder_request("medication"),
        &HistoryAction::Record {
            chart_id: &office.chart_id,
            details: EntryDetails {
                name: "Atorvastatin",
                detail: Some("20 mg at night"),
                source: Some("Patient"),
            },
        },
    )
    .unwrap();
    history::record_problem(
        &db,
        &recorder_request("problem"),
        &HistoryAction::Record {
            chart_id: &office.chart_id,
            details: EntryDetails {
                name: "Bruxism",
                detail: Some("Night guard advised"),
                source: None,
            },
        },
    )
    .unwrap();
    drop(db);
    office.export().unwrap();
    let copy = copy_of(&office);
    let medication: (String, String, String, Option<String>, String) = copy
        .conn()
        .query_row(
            "SELECT chart_id, name, dosage, source, status FROM medication WHERE name = 'Atorvastatin'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        medication,
        (
            office.chart_id.clone(),
            "Atorvastatin".to_string(),
            "20 mg at night".to_string(),
            Some("Patient".to_string()),
            "active".to_string()
        )
    );
    let problem: (String, String, String, String) = copy
        .conn()
        .query_row(
            "SELECT chart_id, name, note, status FROM problem WHERE name = 'Bruxism'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        problem,
        (
            office.chart_id.clone(),
            "Bruxism".to_string(),
            "Night guard advised".to_string(),
            "active".to_string()
        )
    );
}

const SIGNED_NOTE_BODY: &str = "Exam: no caries";
const ADDENDUM_NOTE_BODY: &str = "Exam: no caries; mesial caries on 14 found on review";
const ADDENDUM_REASON: &str = "late finding";

fn record_signed_note_with_addendum(office: &Office) -> (String, String) {
    let mut db = writable(office);
    db.set_clock(utc_clock(19, 15, 0));
    let note_id = notes::add_note_revision(
        &db,
        &recorder_request("note"),
        &NewRevision::First {
            chart_id: &office.chart_id,
            body: SIGNED_NOTE_BODY,
        },
        &RevisionDetails::default(),
    )
    .unwrap();
    let first = chart_events::read_stream(&db, StreamType::Note, &note_id)
        .unwrap()
        .remove(0);
    db.set_clock(utc_clock(19, 16, 0));
    let signed_id = notes::sign_note(
        &db,
        &recorder_request("sign"),
        &NoteSignature {
            note_id: &note_id,
            revision_hash: &first.hash,
        },
    )
    .unwrap();
    db.set_clock(utc_clock(19, 17, 30));
    notes::add_note_revision(
        &db,
        &recorder_request("addendum"),
        &NewRevision::Next {
            note_id: &note_id,
            body: ADDENDUM_NOTE_BODY,
        },
        &RevisionDetails {
            reason: Some(ADDENDUM_REASON),
            ..RevisionDetails::default()
        },
    )
    .unwrap();
    (note_id, signed_id)
}

#[test]
fn a_note_addendum_to_a_signed_note_arrives_in_the_copy_with_its_author_time_and_the_signed_event_it_corrects()
 {
    let office = office_at(utc_clock(19, 14, 0));
    let (note_id, signed_id) = record_signed_note_with_addendum(&office);
    office.export().unwrap();
    let copy = copy_of(&office);
    let mut statement = copy
        .conn()
        .prepare(
            "SELECT type, user_id, recorded_at, json_extract(payload, '$.body'), \
                    json_extract(payload, '$.corrects_signed_event_id'), \
                    json_extract(payload, '$.reason') \
             FROM chart_event WHERE stream_type = 'note' AND stream_id = ?1 ORDER BY stream_seq",
        )
        .unwrap();
    let events: Vec<NoteEvent> = statement
        .query_map([&note_id], |row| {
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
    assert_eq!(
        events,
        [
            (
                "revision_added".to_string(),
                RECORDER_ID.to_string(),
                "2026-11-19T15:00:00.000Z".to_string(),
                Some("Exam: no caries".to_string()),
                None,
                None
            ),
            (
                "signed".to_string(),
                RECORDER_ID.to_string(),
                "2026-11-19T16:00:00.000Z".to_string(),
                None,
                None,
                None
            ),
            (
                "revision_added".to_string(),
                RECORDER_ID.to_string(),
                "2026-11-19T17:30:00.000Z".to_string(),
                Some("Exam: no caries; mesial caries on 14 found on review".to_string()),
                Some(signed_id),
                Some("late finding".to_string())
            ),
        ]
    );
}

#[test]
fn plain_sql_on_the_copy_ages_accounts_receivable_per_responsible_person_to_the_exported_figure() {
    let office = office_at(utc_clock(19, 18, 0));
    let db = writable(&office);
    db.conn()
        .execute(
            "INSERT INTO person (id, first_name, last_name) VALUES ('01JD00000000000000000PAYER2', 'Second', 'Payer')",
            [],
        )
        .unwrap();
    let chart = office.chart_id.clone();
    for line in [
        ReceivableLine::on_chart("aged-35", &chart, "2026-10-15", 3100),
        ReceivableLine::on_chart("aged-35-again", &chart, "2026-10-15", 55),
        ReceivableLine::on_chart("aged-141", &chart, "2026-07-01", 700),
        ReceivableLine::on_chart("aged-75", &chart, "2026-09-05", 90_001),
    ] {
        post_receivable_line(&db, &office, &line.paid_by("01JD00000000000000000PAYER2"));
    }
    drop(db);
    let report = office.export().unwrap();
    let copy = copy_of(&office);
    let mut statement = copy
        .conn()
        .prepare(
            "SELECT line.responsible_person_id, \
                    CASE WHEN julianday(?1) - julianday(entry.occurred_on) <= 30 THEN 'current' \
                         WHEN julianday(?1) - julianday(entry.occurred_on) <= 60 THEN '31-60' \
                         WHEN julianday(?1) - julianday(entry.occurred_on) <= 90 THEN '61-90' \
                         ELSE 'over 90' END, \
                    SUM(line.debit_cents - line.credit_cents) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'accounts_receivable' \
             GROUP BY 1, 2",
        )
        .unwrap();
    let buckets: Vec<(String, String, i64)> = statement
        .query_map([EXPORT_DAY], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let second: BTreeSet<(String, i64)> = buckets
        .iter()
        .filter(|(person, ..)| person == "01JD00000000000000000PAYER2")
        .map(|(_, bucket, cents)| (bucket.clone(), *cents))
        .collect();
    assert_eq!(
        second,
        BTreeSet::from([
            ("31-60".to_string(), 3155),
            ("61-90".to_string(), 90_001),
            ("over 90".to_string(), 700),
        ])
    );
    let aged: i64 = buckets.iter().map(|(.., cents)| cents).sum();
    assert_eq!(
        aged,
        report
            .reconciliation
            .figure(export::RECEIVABLE)
            .unwrap()
            .copy
    );
}

#[test]
fn an_export_that_stops_after_the_copy_has_no_reconciliation_file_and_a_rerun_needs_a_new_folder() {
    let office = office();
    let failure = export::export_after_copy(
        &office.database,
        Some(&office.share),
        &office.destination,
        Clock::System,
        |_| Err(AdminError::Failed("stopped".to_string())),
    )
    .unwrap_err();
    assert_eq!(failure, AdminError::Failed("stopped".to_string()));
    assert_eq!(names_in(&office.destination), [export::DATABASE_FILE]);
    let rerun = office.export().unwrap_err();
    assert_eq!(
        rerun,
        AdminError::Failed(format!(
            "{} is not empty; export into a new or empty folder",
            office.destination.display()
        ))
    );
}

const MOD_TOOTH: &str = "14";
const MOD_SURFACES: &str = "MOD";
const MOD_NUMBERING: &str = "universal";

type ProcedureSite = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn mod_tooth() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(MOD_NUMBERING),
        tooth: Some(MOD_TOOTH),
        surfaces: Some(MOD_SURFACES),
        region_kind: None,
        region: None,
    }
}

fn mod_sites(db: &Db) -> Vec<ProcedureSite> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT procedure_id, numbering_system, tooth, surfaces, region_kind, region \
             FROM anatomical_target WHERE tooth = ?1 AND surfaces = ?2 ORDER BY procedure_id",
        )
        .unwrap();
    statement
        .query_map([MOD_TOOTH, MOD_SURFACES], |row| {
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
        .collect()
}

fn complete_mod_procedure(office: &Office) -> String {
    let db = writable(office);
    assert_eq!(mod_sites(&db), Vec::<ProcedureSite>::new());
    db.conn()
        .execute(
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'chart.complete')",
            [RECORDER_ID],
        )
        .unwrap();
    let (office_id, provider_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT office_id, provider_id FROM procedure WHERE chart_id = ?1 ORDER BY id LIMIT 1",
            [&office.chart_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let code_id = scalar_text(
        &db,
        "SELECT id FROM procedurecode WHERE treatment_area = 'surface' ORDER BY id LIMIT 1",
    );
    let procedure_id = clinical::complete_procedure(
        &db,
        &recorder_request("complete-tooth-14-mod"),
        &CompletedProcedure {
            chart_id: &office.chart_id,
            procedure_code_id: &code_id,
            service_date: prakari::local_time::local_today(&db, &office_id).unwrap(),
            provider_id: &provider_id,
            office_id: &office_id,
            target: mod_tooth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    drop(db);
    procedure_id
}

fn procedure_codes(db: &Db) -> BTreeSet<(String, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT procedure.id, COALESCE(procedurecode.code, '') FROM procedure \
             LEFT JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn every_exported_procedure_resolves_to_the_same_procedure_code_as_in_the_source() {
    let office = office();
    office.export().unwrap();
    let in_source = procedure_codes(&Db::open_prakari(&office.database, Clock::System).unwrap());
    let in_copy = procedure_codes(&copy_of(&office));
    assert!(in_source.len() > 1);
    assert!(in_source.iter().all(|(_, code)| !code.is_empty()));
    assert_eq!(in_copy, in_source);
}

#[test]
fn a_completed_procedure_keeps_its_tooth_and_surfaces_in_the_exported_copy() {
    let office = office();
    let procedure_id = complete_mod_procedure(&office);
    office.export().unwrap();
    assert_eq!(
        mod_sites(&copy_of(&office)),
        vec![(
            procedure_id,
            Some(MOD_NUMBERING.to_string()),
            Some(MOD_TOOTH.to_string()),
            Some(MOD_SURFACES.to_string()),
            None,
            None,
        )]
    );
}

fn procedure_sites(db: &Db) -> BTreeSet<ProcedureSite> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT procedure_id, numbering_system, tooth, surfaces, region_kind, region \
             FROM anatomical_target WHERE procedure_id IS NOT NULL",
        )
        .unwrap();
    statement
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
        .collect()
}

#[test]
fn every_exported_procedure_keeps_the_same_site_as_in_the_source() {
    let office = office();
    office.export().unwrap();
    let in_source = procedure_sites(&Db::open_prakari(&office.database, Clock::System).unwrap());
    let in_copy = procedure_sites(&copy_of(&office));
    assert!(
        in_source
            .iter()
            .any(|(_, _, tooth, surfaces, _, _)| tooth.is_some() && surfaces.is_some())
    );
    assert!(
        in_source
            .iter()
            .any(|(_, _, _, _, region_kind, _)| region_kind.is_some())
    );
    assert_eq!(in_copy, in_source);
}

fn figure_line(label: &str, source: i64, copy: i64, status: &str) -> String {
    format!("{label:<48} {source:>16} {copy:>16}  {status}")
}

fn post_receivable_lines(db: &Db, office: &Office, lines: &[ReceivableLine<'_>]) {
    for line in lines {
        post_receivable_line(db, office, line);
    }
}

fn table_counts(db: &Db) -> Vec<(String, i64)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_schema \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    let tables: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    tables
        .into_iter()
        .map(|table| {
            let quoted = table.replace('"', "\"\"");
            let count: i64 = db
                .conn()
                .query_row(&format!("SELECT COUNT(*) FROM \"{quoted}\""), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

#[test]
fn the_export_command_writes_a_reconciliation_whose_counts_exceptions_and_receivable_match_the_source()
 {
    let office = office();
    let db = writable(&office);
    let imported = imported_chart_of(&db, &office);
    let chart = office.chart_id.clone();
    let export_day = export_day_of(&db);
    let past_day = export_day
        .checked_sub_days(Days::new(7))
        .unwrap()
        .to_string();
    let future_day = export_day
        .checked_add_days(Days::new(30))
        .unwrap()
        .to_string();
    post_receivable_lines(
        &db,
        &office,
        &[
            ReceivableLine::on_chart("bin-imported-1", &imported, &past_day, 2000),
            ReceivableLine::on_chart("bin-imported-2", &imported, &past_day, 1100),
            ReceivableLine::on_chart("bin-no-person", &chart, &past_day, 700).without_person(),
            ReceivableLine::on_chart("bin-future-1", &chart, &future_day, 40_000),
            ReceivableLine::on_chart("bin-future-2", &chart, &future_day, 30_000),
            ReceivableLine::on_chart("bin-future-3", &chart, &future_day, 20_001),
        ],
    );
    let source_report = audited_receivable_total(&db, export_day);
    let tables = table_counts(&db);
    let patients: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM patient", [], |row| row.get(0))
        .unwrap();
    let documents: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM document", [], |row| row.get(0))
        .unwrap();
    let ledger_lines: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM journal_line", [], |row| row.get(0))
        .unwrap();
    let debits: i64 = db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents), 0) FROM journal_line",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let credits: i64 = db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(credit_cents), 0) FROM journal_line",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let source_receivable: i64 = db
        .conn()
        .query_row(RECEIVABLE_SQL, [], |row| row.get(0))
        .unwrap();
    drop(db);

    let excluded_cents = 3100 + 700 + 90_001;
    assert!(source_receivable > excluded_cents);
    assert_eq!(source_receivable - excluded_cents, source_report);
    assert!(!office.destination.exists());

    let output = run_export(&office);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout.trim_end(),
        format!(
            "exported {patients} patients, {documents} documents and {ledger_lines} ledger lines to {}; accounts receivable {source_receivable} cents in the copy",
            office.destination.display()
        )
    );

    let text = office.file(export::RECONCILIATION_FILE);
    assert!(text.starts_with("Reconciliation of the export: PASS\n"));
    assert!(!text.contains("DIFFERS"));
    assert!(!text.contains("PROBLEM:"));
    let lines: Vec<&str> = text.lines().collect();
    for (label, count) in [
        (export::PATIENTS, patients),
        (export::DOCUMENTS, documents),
        (export::LEDGER_LINES, ledger_lines),
        (export::DEBITS, debits),
        (export::CREDITS, credits),
        (export::RECEIVABLE, source_receivable),
        (export::RECEIVABLE_REPORT, source_report),
    ] {
        let expected = figure_line(label, count, count, "match");
        assert!(lines.contains(&expected.as_str()), "missing {expected}");
    }
    assert!(tables.len() > 20);
    let table_lines = lines
        .iter()
        .filter(|line| line.starts_with("rows in "))
        .count();
    assert_eq!(table_lines, tables.len());
    for (table, count) in &tables {
        let expected = figure_line(&format!("rows in {table}"), *count, *count, "match");
        assert!(lines.contains(&expected.as_str()), "missing {expected}");
    }
    let expected_tie = format!(
        "Accounts receivable tie: the copy's ledger {source_receivable} less the source's A/R report {source_report} is {excluded_cents} cents; the exceptions are {excluded_cents} cents"
    );
    assert!(
        lines.contains(&expected_tie.as_str()),
        "missing {expected_tie}"
    );
    assert_eq!(
        exceptions_block(&office),
        [
            EXCEPTIONS_HEADER.to_string(),
            exception_line(OFFICE_CHART_REASON, 2, 3100),
            exception_line(NO_PERSON_REASON, 1, 700),
            exception_line(AFTER_EXPORT_DAY_REASON, 3, 90_001),
        ]
    );
}

type AttributedNoteEvent = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

#[test]
fn the_export_command_keeps_each_image_note_addendum_and_procedure_code_with_its_meaning() {
    let office = office();
    let (note_id, signed_id) = record_signed_note_with_addendum(&office);
    let source_codes =
        procedure_codes(&Db::open_prakari_for_reading(&office.database, Clock::System).unwrap());
    assert!(!office.destination.exists());

    let output = run_export(&office);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_eq!(office.manifest_rows().len(), 3);
    let radiograph = office.manifest_row(&office.radiograph_id);
    assert_eq!(radiograph[column("patient_id")], office.patient_id);
    assert_eq!(radiograph[column("chart_id")], office.chart_id);
    assert_eq!(radiograph[column("kind")], "radiograph");
    assert_eq!(radiograph[column("teeth")], format!("[\"{TOOTH}\"]"));
    assert_eq!(radiograph[column("procedure_id")], office.procedure_id);
    assert_eq!(radiograph[column("acquired_on")], RADIOGRAPH_DATE);
    assert_eq!(radiograph[column("relative_path")], office.radiograph_path);
    assert_eq!(radiograph[column("file")], "present");
    assert_eq!(
        radiograph[column("bytes")],
        RADIOGRAPH_BYTES.len().to_string()
    );
    assert_eq!(radiograph[column("sha256")], sha256_hex(RADIOGRAPH_BYTES));
    assert_eq!(
        fs::read(
            office
                .destination
                .join(export::DOCUMENTS_FOLDER)
                .join(&office.radiograph_path)
        )
        .unwrap(),
        RADIOGRAPH_BYTES
    );

    let photo = office.manifest_row(&office.photo_id);
    assert_eq!(photo[column("teeth")], "[]");
    assert_eq!(photo[column("acquired_on")], "");
    assert_eq!(photo[column("procedure_id")], "");
    assert_eq!(photo[column("file")], "present");

    let copy = copy_of(&office);
    let (body, stored_signed_id): (String, Option<String>) = copy
        .conn()
        .query_row(
            "SELECT body, signed_event_id FROM note WHERE id = ?1",
            [&note_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(body, ADDENDUM_NOTE_BODY);
    assert_eq!(stored_signed_id, Some(signed_id.clone()));

    let mut statement = copy
        .conn()
        .prepare(
            "SELECT event.type, event.user_id, user.name, event.recorded_at, \
                    json_extract(event.payload, '$.body'), \
                    json_extract(event.payload, '$.corrects_signed_event_id'), \
                    json_extract(event.payload, '$.reason') \
             FROM chart_event event \
             JOIN user ON user.id = event.user_id \
             WHERE event.stream_type = 'note' AND event.stream_id = ?1 \
             ORDER BY event.stream_seq",
        )
        .unwrap();
    let events: Vec<AttributedNoteEvent> = statement
        .query_map([&note_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        events,
        [
            (
                "revision_added".to_string(),
                RECORDER_ID.to_string(),
                "Recorder".to_string(),
                "2026-11-19T15:00:00.000Z".to_string(),
                Some(SIGNED_NOTE_BODY.to_string()),
                None,
                None,
            ),
            (
                "signed".to_string(),
                RECORDER_ID.to_string(),
                "Recorder".to_string(),
                "2026-11-19T16:00:00.000Z".to_string(),
                None,
                None,
                None,
            ),
            (
                "revision_added".to_string(),
                RECORDER_ID.to_string(),
                "Recorder".to_string(),
                "2026-11-19T17:30:00.000Z".to_string(),
                Some(ADDENDUM_NOTE_BODY.to_string()),
                Some(signed_id),
                Some(ADDENDUM_REASON.to_string()),
            ),
        ]
    );

    let copy_codes = procedure_codes(&copy);
    assert!(source_codes.len() > 1);
    assert!(source_codes.iter().all(|(_, code)| !code.is_empty()));
    assert_eq!(copy_codes, source_codes);
    assert!(
        copy_codes
            .iter()
            .any(|(id, code)| id == &office.procedure_id && !code.is_empty())
    );
}

type PatientSummaryRow = (String, String, String, i64, i64);

const PATIENT_SUMMARY_SQL: &str = "\
    SELECT patient.id, \
           person.last_name, \
           person.first_name, \
           COALESCE(( \
               SELECT COUNT(*) FROM chart \
               JOIN procedure ON procedure.chart_id = chart.id \
               WHERE chart.patient_id = patient.id AND procedure.status = 'completed' \
           ), 0), \
           COALESCE(( \
               SELECT SUM(journal_line.debit_cents - journal_line.credit_cents) FROM chart \
               JOIN journal_line ON journal_line.chart_id = chart.id \
               JOIN account ON account.id = journal_line.account_id \
               WHERE chart.patient_id = patient.id AND account.role = 'accounts_receivable' \
           ), 0) \
    FROM patient \
    JOIN person ON person.id = patient.person_id \
    ORDER BY patient.id";

const PATIENT_SUMMARY_TABLES: [&str; 6] = [
    "account",
    "chart",
    "journal_line",
    "patient",
    "person",
    "procedure",
];

fn patient_summary_rows(db: &Db) -> Vec<PatientSummaryRow> {
    let mut statement = db.conn().prepare(PATIENT_SUMMARY_SQL).unwrap();
    statement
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
        .collect()
}

#[test]
fn the_export_command_on_demo_data_gives_a_copy_that_plain_sqlite_opens_and_queries() {
    let office = office();
    assert!(!office.destination.exists());
    let output = run_export(&office);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let copy_bytes = fs::read(office.copy()).unwrap();
    assert!(copy_bytes.starts_with(b"SQLite format 3\0"));
    assert_eq!(journal_mode_bytes(&office.copy()), [1, 1]);
    assert_eq!(names_in(&office.destination), EXPORT_FILES);
    assert!(!office.destination.join("prakari.sqlite-wal").exists());
    assert!(!office.destination.join("prakari.sqlite-journal").exists());

    let source_db = Db::open_prakari_for_reading(&office.database, Clock::System).unwrap();
    let from_source = patient_summary_rows(&source_db);
    let copy_db = copy_of(&office);
    let from_copy = patient_summary_rows(&copy_db);
    assert!(from_copy.len() > 1);
    assert!(
        from_copy
            .iter()
            .any(|(_, _, _, completed, _)| *completed > 0)
    );
    assert!(from_copy.iter().any(|(_, _, _, _, balance)| *balance != 0));
    assert_eq!(from_copy, from_source);
    assert_eq!(journal_mode_bytes(&office.copy()), [1, 1]);
    assert_eq!(names_in(&office.destination), EXPORT_FILES);

    let dictionary = office.file(export::DICTIONARY_FILE);
    for table in PATIENT_SUMMARY_TABLES {
        assert!(
            section(&dictionary, table).contains("\n| id | "),
            "{table} section missing from dictionary"
        );
    }
}

#[test]
fn signed_consents_and_their_form_files_arrive_intact_in_the_export() {
    let office = office();
    let mut db = Db::open_prakari(&office.database, office.clock).unwrap();
    db.set_share_root(office.share.clone());
    let signer_person_id: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&office.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let pdf_hipaa = b"%PDF-1.4\nhipaa signed consent\n%%EOF\n";
    let pdf_financial = b"%PDF-1.4\nfinancial policy signed\n%%EOF\n";
    let pdf_treatment = b"%PDF-1.4\ntreatment consent signed\n%%EOF\n";
    let rel_hipaa = format!("{}/hipaa.pdf", office.chart_id);
    let rel_financial = format!("{}/financial.pdf", office.chart_id);
    let rel_treatment = format!("{}/treatment.pdf", office.chart_id);
    fs::create_dir_all(office.share.join(&office.chart_id)).unwrap();
    fs::write(office.share.join(&rel_hipaa), pdf_hipaa).unwrap();
    fs::write(office.share.join(&rel_financial), pdf_financial).unwrap();
    fs::write(office.share.join(&rel_treatment), pdf_treatment).unwrap();

    let mut filed_docs: Vec<(String, String, Vec<u8>)> = Vec::new();
    for (idx, (form_type, rel, bytes)) in [
        (
            prakari::forms::FormType::HipaaAcknowledgment,
            rel_hipaa.as_str(),
            pdf_hipaa.as_slice(),
        ),
        (
            prakari::forms::FormType::FinancialPolicy,
            rel_financial.as_str(),
            pdf_financial.as_slice(),
        ),
        (
            prakari::forms::FormType::TreatmentConsent,
            rel_treatment.as_str(),
            pdf_treatment.as_slice(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("export-consent-{idx}");
        let filed = prakari::forms::file_signed_form(
            &db,
            &CommandRequest {
                user_id: demo::DEMO_STOCK_FRONT_DESK_USER_ID,
                idempotency_key: &key,
                request_hash: &key,
            },
            &prakari::forms::FormFiling {
                patient_id: &office.patient_id,
                relative_path: rel,
                form_type,
                signer_name: "Consent Signer",
                signer_person_id: Some(&signer_person_id),
                signed_on: NaiveDate::from_ymd_opt(2026, 3, 14).unwrap(),
                filed_from: "desk",
            },
        )
        .unwrap();
        filed_docs.push((filed.document_id, rel.to_string(), bytes.to_vec()));
    }
    drop(db);

    let report = office.export().unwrap();
    assert!(report.problems().is_empty(), "{:?}", report.problems());

    let copy = copy_of(&office);
    let mut stmt = copy
        .conn()
        .prepare(
            "SELECT form_type, signer_name, signer_person_id, signed_on, filed_from, document_id \
             FROM form_signature WHERE patient_id = ?1 ORDER BY form_type",
        )
        .unwrap();
    type ExportedConsentRow = (
        String,
        Option<String>,
        Option<String>,
        String,
        String,
        Option<String>,
    );
    let exported_consents: Vec<ExportedConsentRow> = stmt
        .query_map([&office.patient_id], |row| {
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
    assert_eq!(exported_consents.len(), 3);
    assert_eq!(exported_consents[0].0, "financial_policy");
    assert_eq!(exported_consents[1].0, "hipaa_acknowledgment");
    assert_eq!(exported_consents[2].0, "treatment_consent");
    for (_, signer_name, signer, signed_on, filed_from, document_id) in &exported_consents {
        assert_eq!(signer_name.as_deref(), Some("Consent Signer"));
        assert_eq!(signer.as_deref(), Some(signer_person_id.as_str()));
        assert_eq!(signed_on, "2026-03-14");
        assert_eq!(filed_from, "desk");
        assert!(document_id.is_some());
    }

    for (doc_id, rel, expected_bytes) in filed_docs {
        let row = office.manifest_row(&doc_id);
        assert_eq!(row[column("kind")], "form");
        assert_eq!(row[column("file")], "present");
        assert_eq!(row[column("sha256")], sha256_hex(&expected_bytes));
        assert_eq!(row[column("recorded_sha256")], sha256_hex(&expected_bytes));
        assert_eq!(
            fs::read(office.destination.join(export::DOCUMENTS_FOLDER).join(&rel)).unwrap(),
            expected_bytes
        );
    }
}

async fn sign_in_cookie(app: &axum::Router, user_id: &str) -> String {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{Method, Request, StatusCode, header};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "user_id": user_id }).to_string(),
        ))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        41234,
    )));
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|raw| raw.split(';').next().map(str::to_string))
        .unwrap()
}

async fn post_export_api(
    app: &axum::Router,
    cookie: Option<&str>,
    body: serde_json::Value,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::body::{Body, to_bytes};
    use axum::extract::ConnectInfo;
    use axum::http::{Method, Request, header};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/practice/export")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(c) = cookie {
        builder = builder.header(header::COOKIE, c);
    }
    let mut req = builder.body(Body::from(body.to_string())).unwrap();
    req.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        41234,
    )));
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

const OWNER_USER_ID: &str = "01JD0000000000000000000013";

#[tokio::test]
async fn practice_export_endpoint_returns_reconciled_counts_dictionary_and_audits_for_owner() {
    let fixed = chrono::DateTime::parse_from_rfc3339("2026-04-15T16:30:00.000Z").unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(fixed)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let store = api::store::Store::spawn(db);
    let app = api::app::router(
        api::app::AppState::new(store.clone(), api::app::Mode::Demo),
        None,
    );
    let owner_cookie = sign_in_cookie(&app, OWNER_USER_ID).await;

    let (status, payload) = post_export_api(
        &app,
        Some(&owner_cookie),
        serde_json::json!({ "idempotency_key": "owner-export-1" }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(payload["reconciliation_ok"], true);
    assert_eq!(payload["ledger_balanced"], true);
    assert_eq!(payload["receivable_cents"], payload["ar_report_cents"]);
    assert!(payload["counts"]["patients"].as_i64().unwrap() >= 34);
    assert!(payload["counts"]["guardians"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["coverages"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["appointments"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["treatment_plans"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["procedures"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["clinical_notes"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["perio_exams"].as_i64().unwrap() >= 1);
    assert!(
        payload["counts"]["medical_history_entries"]
            .as_i64()
            .unwrap()
            >= 1
    );
    assert!(payload["counts"]["consents"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["journal_entries"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["journal_lines"].as_i64().unwrap() >= 2);
    assert!(payload["counts"]["documents"].as_i64().unwrap() >= 1);
    assert!(payload["counts"]["imported_claims"].as_i64().unwrap() >= 1);

    let dictionary = payload["dictionary_markdown"].as_str().unwrap();
    assert!(dictionary.contains("\n## form_signature\n"));
    assert!(dictionary.contains("\n## imported_claim\n"));
    assert!(dictionary.contains("\n## patient\n"));
    assert!(dictionary.contains("\n## journal_line\n"));
    assert_eq!(
        dictionary.matches("\n## ").count(),
        payload["tables"].as_array().unwrap().len()
    );

    let (replay_status, replay_payload) = post_export_api(
        &app,
        Some(&owner_cookie),
        serde_json::json!({ "idempotency_key": "owner-export-1" }),
    )
    .await;
    assert_eq!(replay_status, axum::http::StatusCode::OK);
    assert_eq!(replay_payload["export_id"], payload["export_id"]);

    store
        .call(|db| {
            let audit_count: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action = 'practice_export' AND outcome = 'success' AND user_id = ?1",
                    [OWNER_USER_ID],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(audit_count, 1);
            let export_rows: (i64, i64) = db
                .conn()
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(phi), 0) FROM report_export \
                     WHERE report = 'practice_export' AND user_id = ?1",
                    [OWNER_USER_ID],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(export_rows, (1, 1));
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn practice_export_endpoint_refuses_non_owner_office_scoped_grant_and_unknown_fields() {
    let fixed = chrono::DateTime::parse_from_rfc3339("2026-04-15T16:30:00.000Z").unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(fixed)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    let office_id: String = db
        .conn()
        .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    let scoped_user_id = "01JD000000000000000EXP0099";
    let scoped_role_id = "01JD000000000000000EXP0098";
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Office Scoped Exporter')",
            [scoped_user_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO role (id, name) VALUES (?1, 'Scoped Export')",
            [scoped_role_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'phi.export')",
            [scoped_role_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
             VALUES ('01JD000000000000000EXP0097', ?1, ?2, ?3, '2020-01-01')",
            [scoped_user_id, scoped_role_id, office_id.as_str()],
        )
        .unwrap();
    let store = api::store::Store::spawn(db);
    let app = api::app::router(
        api::app::AppState::new(store.clone(), api::app::Mode::Demo),
        None,
    );

    let (unauth_status, _) = post_export_api(
        &app,
        None,
        serde_json::json!({ "idempotency_key": "unauth-export" }),
    )
    .await;
    assert_eq!(unauth_status, axum::http::StatusCode::UNAUTHORIZED);

    for (idx, user_id) in [
        demo::DEMO_STOCK_FRONT_DESK_USER_ID,
        demo::DEMO_BILLING_USER_ID,
        demo::DEMO_USER_ID,
        scoped_user_id,
    ]
    .into_iter()
    .enumerate()
    {
        let cookie = sign_in_cookie(&app, user_id).await;
        let (status, payload) = post_export_api(
            &app,
            Some(&cookie),
            serde_json::json!({ "idempotency_key": format!("denied-export-{idx}") }),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{user_id}");
        assert_eq!(payload["error"], "forbidden", "{user_id}");
    }

    store
        .call(|db| {
            let denied_count: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action = 'practice_export' AND outcome = 'denied'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(denied_count, 4);
            let export_rows: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM report_export WHERE report = 'practice_export'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(export_rows, 0);
        })
        .await
        .unwrap();

    let owner_cookie = sign_in_cookie(&app, OWNER_USER_ID).await;
    let (bad_status, _) = post_export_api(
        &app,
        Some(&owner_cookie),
        serde_json::json!({ "idempotency_key": "owner-extra", "extra": true }),
    )
    .await;
    assert_eq!(bad_status, axum::http::StatusCode::BAD_REQUEST);
}
