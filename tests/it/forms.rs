use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use prakari::breakglass::{self, NewBreakglassUse};
use prakari::chart_summary::chart_summary;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::day_book;
use prakari::db::{Clock, Db};
use prakari::documents::{
    DocumentError, DocumentKind, NewDocument, chart_documents, document_file, register_document,
    unregistered_files,
};
use prakari::forms::{
    FILE_SIGNED_FORM, FormError, FormFiling, FormStatus, FormSummary, FormType, HipaaRefusal,
    HipaaRefusalReason, RECORD_HIPAA_REFUSAL, file_signed_form, patient_forms,
    record_hipaa_refusal, signed_form_file, unfiled_form_files, unfiled_form_files_up_to,
};
use prakari::local_time::LocalRange;
use prakari::patients::{NewPerson, create_person};
use prakari::permissions::Permission;
use prakari::schedule::{NewAppointment, ResourceSegment, book_appointment};
use prakari::sha256::sha256_hex;

const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];
const PEER_IP: &str = "10.24.8.19";
const SECOND_PEER_IP: &str = "10.24.8.20";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const FRONT_DESK_USER: &str = "01JA0000000000000000000301";
const BILLING_USER: &str = "01JA0000000000000000000302";
const CHART_ONLY_USER: &str = "01JA0000000000000000000303";
const SCHEDULE_ONLY_USER: &str = "01JA0000000000000000000304";
const CHICAGO_PATIENT_VIEW_USER: &str = "01JA0000000000000000000305";
const IMPORTED_CHART: &str = "01JA0000000000000000000314";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Share {
        let root = std::env::temp_dir().join(format!(
            "prakari-forms-{}-{}",
            std::process::id(),
            NEXT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        Share { root }
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Case {
    books: Books,
    share: Share,
}

impl Case {
    fn new() -> Self {
        let share = Share::new();
        let mut books = books();
        books.db.set_share_root(share.root.clone());
        insert_user_with_template(&books.db, FRONT_DESK_USER, "Front Desk", "fd");
        insert_user_with_template(&books.db, BILLING_USER, "Billing Coord", "bil");
        Case { books, share }
    }

    fn db(&self) -> &Db {
        &self.books.db
    }

    fn set_clock(&mut self, text: &str) {
        self.books.db.set_clock(fixed_clock(text));
    }

    fn put(&self, file_name: &str, bytes: &[u8]) -> String {
        let path = format!("{}/{file_name}", self.books.chart_id);
        self.share.write(&path, bytes);
        path
    }

    fn put_on(&self, chart_id: &str, file_name: &str, bytes: &[u8]) -> String {
        let path = format!("{chart_id}/{file_name}");
        self.share.write(&path, bytes);
        path
    }

    fn add_other_patient(&self) -> (String, String) {
        let (patient_id, _person_id) = new_patient(self.db(), "other-patient", "Other", "Patient");
        let chart_id: String = self
            .db()
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                [&patient_id],
                |row| row.get(0),
            )
            .unwrap();
        (patient_id, chart_id)
    }
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn utc(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.3fZ").unwrap()
}

fn fixed_clock(text: &str) -> Clock {
    let at: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(text).unwrap();
    Clock::Fixed(at)
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

#[test]
fn form_signature_schema_enforces_checks_immutability_triggers_and_fk_indexes() {
    let case = Case::new();
    let (_other_patient, other_chart) = case.add_other_patient();
    let db = case.db();
    let form_path = case.put("hipaa.pdf", PDF_BYTES);
    let form_doc = register_document(
        db,
        &req(PRAKARI_ACTOR, "doc-form"),
        &NewDocument {
            chart_id: &case.books.chart_id,
            relative_path: &form_path,
            kind: DocumentKind::Form,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    let xray_path = case.put("xray.png", PNG_BYTES);
    let xray_doc = register_document(
        db,
        &req(PRAKARI_ACTOR, "doc-xray"),
        &NewDocument {
            chart_id: &case.books.chart_id,
            relative_path: &xray_path,
            kind: DocumentKind::Radiograph,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    let other_path = case.put_on(&other_chart, "other-form.pdf", PDF_BYTES);
    let other_form_doc = register_document(
        db,
        &req(PRAKARI_ACTOR, "doc-other-form"),
        &NewDocument {
            chart_id: &other_chart,
            relative_path: &other_path,
            kind: DocumentKind::Form,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    db.conn()
        .execute(
            "INSERT INTO chart (id, patient_id, role, name, document_folder) \
             VALUES (?1, ?2, 'imported', 'Old system', ?1)",
            rusqlite::params![IMPORTED_CHART, &case.books.patient_id],
        )
        .unwrap();
    let imported_doc = "01JA0000000000000000000399";
    db.conn()
        .execute(
            "INSERT INTO document (id, chart_id, relative_path, checksum, kind, \
                                   media_type, status, teeth, last_event_id) \
             SELECT ?1, ?2, ?2 || '/imp.pdf', \
                    '0000000000000000000000000000000000000000000000000000000000000000', \
                    'form', 'application/pdf', 'registered', '[]', id \
             FROM chart_event LIMIT 1",
            rusqlite::params![imported_doc, IMPORTED_CHART],
        )
        .unwrap();
    let cmd: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    let insert = |id: &str,
                  pos: i64,
                  patient_id: &str,
                  form_type: &str,
                  status: &str,
                  doc: Option<&str>,
                  signer: Option<&str>,
                  signer_person: Option<&str>,
                  reason: Option<&str>,
                  note: Option<&str>,
                  signed_on: &str,
                  filed_at: &str,
                  filed_from: &str| {
        db.conn().execute(
            "INSERT INTO form_signature ( \
                id, position, patient_id, form_type, status, document_id, signer_name, \
                signer_person_id, refusal_reason, refusal_note, signed_on, filed_at, \
                filed_by, filed_from, command_id \
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            rusqlite::params![
                id,
                pos,
                patient_id,
                form_type,
                status,
                doc,
                signer,
                signer_person,
                reason,
                note,
                signed_on,
                filed_at,
                PRAKARI_ACTOR,
                filed_from,
                cmd,
            ],
        )
    };

    insert(
        "fs-1",
        1,
        &case.books.patient_id,
        "hipaa_acknowledgment",
        "on_file",
        Some(&form_doc),
        Some("Jane Doe"),
        Some(&case.books.person_id),
        None,
        None,
        "2026-04-15",
        "2026-04-15T15:00:00.000Z",
        PEER_IP,
    )
    .unwrap();

    insert(
        "fs-2",
        2,
        &case.books.patient_id,
        "hipaa_acknowledgment",
        "declined",
        None,
        None,
        None,
        Some("patient_refused"),
        Some("Patient read notice and declined"),
        "2026-04-15",
        "2026-04-15T15:01:00.000Z",
        PEER_IP,
    )
    .unwrap();

    assert!(
        insert(
            "bad-pos",
            0,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("emergency"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "dup-pos",
            1,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("emergency"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "bad-type",
            3,
            &case.books.patient_id,
            "marketing_consent",
            "declined",
            None,
            None,
            None,
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "bad-status",
            4,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "missing",
            None,
            None,
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "on-file-no-doc",
            5,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            None,
            Some("Jane Doe"),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "on-file-no-signer",
            6,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(&form_doc),
            None,
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "on-file-untrimmed-signer",
            7,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(&form_doc),
            Some(" Jane "),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "on-file-with-reason",
            8,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "on_file",
            Some(&form_doc),
            Some("Jane Doe"),
            None,
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "on-file-with-note",
            9,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "on_file",
            Some(&form_doc),
            Some("Jane Doe"),
            None,
            None,
            Some("stray note"),
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-financial",
            10,
            &case.books.patient_id,
            "financial_policy",
            "declined",
            None,
            None,
            None,
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-consent",
            11,
            &case.books.patient_id,
            "treatment_consent",
            "declined",
            None,
            None,
            None,
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-with-doc",
            12,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            Some(&form_doc),
            None,
            None,
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-with-signer-person",
            13,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            Some(&case.books.person_id),
            Some("patient_refused"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-no-reason",
            14,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-bad-reason",
            15,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("forgot"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "declined-blank-note",
            16,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("other"),
            Some("   "),
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "bad-date",
            17,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("other"),
            None,
            "04/15/2026",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "blank-filed-at",
            18,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("other"),
            None,
            "2026-04-15",
            "",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "blank-filed-from",
            19,
            &case.books.patient_id,
            "hipaa_acknowledgment",
            "declined",
            None,
            None,
            None,
            Some("other"),
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            "  ",
        )
        .is_err()
    );
    assert!(
        insert(
            "dup-doc",
            20,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(&form_doc),
            Some("Jane Doe"),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .is_err()
    );
    assert!(
        insert(
            "xray-doc",
            21,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(&xray_doc),
            Some("Jane Doe"),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .unwrap_err()
        .to_string()
        .contains("form signature document must be a form on the patient office chart")
    );
    assert!(
        insert(
            "other-patient-doc",
            22,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(&other_form_doc),
            Some("Jane Doe"),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .unwrap_err()
        .to_string()
        .contains("form signature document must be a form on the patient office chart")
    );
    assert!(
        insert(
            "imported-chart-doc",
            23,
            &case.books.patient_id,
            "financial_policy",
            "on_file",
            Some(imported_doc),
            Some("Jane Doe"),
            None,
            None,
            None,
            "2026-04-15",
            "2026-04-15T15:02:00.000Z",
            PEER_IP,
        )
        .unwrap_err()
        .to_string()
        .contains("form signature document must be a form on the patient office chart")
    );
    assert!(
        db.conn()
            .execute(
                "UPDATE form_signature SET signer_name = 'Changed' WHERE id = 'fs-1'",
                [],
            )
            .unwrap_err()
            .to_string()
            .contains("form signature is immutable")
    );
    assert!(
        db.conn()
            .execute("DELETE FROM form_signature WHERE id = 'fs-1'", [])
            .unwrap_err()
            .to_string()
            .contains("form signature is immutable")
    );

    let columns = |index_name: &str| -> Vec<String> {
        let mut statement = db
            .conn()
            .prepare(&format!("PRAGMA index_info('{index_name}')"))
            .unwrap();
        statement
            .query_map([], |row| row.get(2))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(columns("form_signature_patient"), vec!["patient_id"]);
    assert_eq!(columns("form_signature_document"), vec!["document_id"]);
    assert_eq!(
        columns("form_signature_signer_person"),
        vec!["signer_person_id"]
    );
    assert_eq!(columns("form_signature_filed_by"), vec!["filed_by"]);
    assert_eq!(columns("form_signature_command"), vec!["command_id"]);
}

#[test]
fn filing_a_signed_form_creates_a_form_document_and_signature_row_atomically() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T17:30:00.000Z");
    let db = case.db();
    let path = case.put("hipaa-signed.pdf", PDF_BYTES);

    let filed = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "file-hipaa"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &path,
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "  Alex Rivera  ",
            signer_person_id: Some(&case.books.person_id),
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();

    let (kind, checksum, acquired_on): (String, String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT kind, checksum, acquired_on FROM document WHERE id = ?1",
            [&filed.document_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(kind, "form");
    assert_eq!(checksum, sha256_hex(PDF_BYTES));
    assert_eq!(acquired_on.as_deref(), Some("2026-04-15"));

    let (audit_action, audit_target, audit_patient, audit_outcome): (
        String,
        String,
        Option<String>,
        String,
    ) = db
        .conn()
        .query_row(
            "SELECT action, target_table, patient_id, outcome \
             FROM audit_event WHERE target_id = ?1",
            [&filed.form_signature_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(audit_action, FILE_SIGNED_FORM);
    assert_eq!(audit_target, "form_signature");
    assert_eq!(
        audit_patient.as_deref(),
        Some(case.books.patient_id.as_str())
    );
    assert_eq!(audit_outcome, "success");

    case.share.write(&path, b"changed-after-filing");
    let replayed = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "file-hipaa"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &path,
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "  Alex Rivera  ",
            signer_person_id: Some(&case.books.person_id),
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();
    assert_eq!(replayed, filed);
}

#[test]
fn filing_refusal_rolls_back_both_document_and_signature_atomically() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T17:30:00.000Z");
    let db = case.db();
    let path = case.put("policy.pdf", PDF_BYTES);

    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "blank-signer"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &path,
                form_type: FormType::FinancialPolicy,
                signer_name: "   ",
                signer_person_id: None,
                signed_on: day("2026-04-15"),
                filed_from: PEER_IP,
            },
        ),
        Err(CommandError::Form(FormError::SignerNameBlank))
    ));
    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "future-date"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &path,
                form_type: FormType::FinancialPolicy,
                signer_name: "Alex Rivera",
                signer_person_id: None,
                signed_on: day("2026-04-16"),
                filed_from: PEER_IP,
            },
        ),
        Err(CommandError::Form(FormError::SignedOnInFuture))
    ));
    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "unknown-signer"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &path,
                form_type: FormType::FinancialPolicy,
                signer_name: "Alex Rivera",
                signer_person_id: Some(MISSING_ID),
                signed_on: day("2026-04-15"),
                filed_from: PEER_IP,
            },
        ),
        Err(CommandError::Form(FormError::SignerPersonUnknown))
    ));
    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "blank-peer"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &path,
                form_type: FormType::FinancialPolicy,
                signer_name: "Alex Rivera",
                signer_person_id: None,
                signed_on: day("2026-04-15"),
                filed_from: " ",
            },
        ),
        Err(CommandError::Form(FormError::FiledFromBlank))
    ));
    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "missing-file"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &format!("{}/does-not-exist.pdf", case.books.chart_id),
                form_type: FormType::FinancialPolicy,
                signer_name: "Alex Rivera",
                signer_person_id: None,
                signed_on: day("2026-04-15"),
                filed_from: PEER_IP,
            },
        ),
        Err(CommandError::Form(FormError::Document(
            DocumentError::FileUnreadable(_)
        )))
    ));

    let doc_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM document", [], |row| row.get(0))
        .unwrap();
    let sig_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM form_signature", [], |row| row.get(0))
        .unwrap();
    assert_eq!(doc_count, 0);
    assert_eq!(sig_count, 0);
}

#[test]
fn form_signature_stores_signer_name_dates_utc_filed_at_and_peer_address() {
    let mut case = Case::new();
    case.set_clock("2026-04-16T02:30:00.000Z");
    let db = case.db();
    let guardian_person = create_person(
        db,
        &req(FRONT_DESK_USER, "create-guardian"),
        &NewPerson {
            first_name: "Morgan",
            last_name: "Rivera",
            birth_date: Some(day("1980-05-10")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let path = case.put("consent.pdf", PDF_BYTES);

    assert!(matches!(
        file_signed_form(
            db,
            &req(FRONT_DESK_USER, "utc-tomorrow-but-local-today-plus-one"),
            &FormFiling {
                patient_id: &case.books.patient_id,
                relative_path: &path,
                form_type: FormType::TreatmentConsent,
                signer_name: "Morgan Rivera",
                signer_person_id: Some(&guardian_person),
                signed_on: day("2026-04-16"),
                filed_from: PEER_IP,
            },
        ),
        Err(CommandError::Form(FormError::SignedOnInFuture))
    ));

    let filed = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "guardian-consent"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &path,
            form_type: FormType::TreatmentConsent,
            signer_name: "Morgan Rivera",
            signer_person_id: Some(&guardian_person),
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();

    let summary = patient_forms(
        db,
        &Reader {
            user_id: FRONT_DESK_USER,
        },
        &case.books.patient_id,
    )
    .unwrap();
    assert_eq!(summary.missing_count, 2);
    assert_eq!(
        summary.forms[2],
        FormSummary {
            form_type: FormType::TreatmentConsent,
            status: FormStatus::OnFile {
                form_signature_id: filed.form_signature_id,
                document_id: filed.document_id,
                signed_on: day("2026-04-15"),
                signer_name: "Morgan Rivera".to_string(),
                signer_person_id: Some(guardian_person),
                filed_at: utc("2026-04-16T02:30:00.000Z"),
                filed_by: "Front Desk".to_string(),
                filed_from: PEER_IP.to_string(),
            },
        }
    );
}

#[test]
fn hipaa_good_faith_refusal_satisfies_hipaa_requirement_and_is_superseded_by_later_signed_form() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T16:00:00.000Z");
    let db = case.db();
    let reader = Reader {
        user_id: FRONT_DESK_USER,
    };

    let refused = record_hipaa_refusal(
        db,
        &req(FRONT_DESK_USER, "hipaa-refusal-1"),
        &HipaaRefusal {
            patient_id: &case.books.patient_id,
            reason: HipaaRefusalReason::PatientRefused,
            note: Some("  Offered copy at check-in; patient declined to sign  "),
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();

    let audit_action: String = db
        .conn()
        .query_row(
            "SELECT action FROM audit_event WHERE target_id = ?1",
            [&refused.form_signature_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_action, RECORD_HIPAA_REFUSAL);

    let after_refusal = patient_forms(db, &reader, &case.books.patient_id).unwrap();
    assert_eq!(after_refusal.missing_count, 2);
    assert_eq!(
        after_refusal.forms[0],
        FormSummary {
            form_type: FormType::HipaaAcknowledgment,
            status: FormStatus::Declined {
                form_signature_id: refused.form_signature_id.clone(),
                refusal_reason: HipaaRefusalReason::PatientRefused,
                refusal_note: Some(
                    "Offered copy at check-in; patient declined to sign".to_string()
                ),
                signed_on: day("2026-04-15"),
                filed_at: utc("2026-04-15T16:00:00.000Z"),
                filed_by: "Front Desk".to_string(),
                filed_from: PEER_IP.to_string(),
            },
        }
    );
    assert!(matches!(
        signed_form_file(
            db,
            &reader,
            &case.books.patient_id,
            &refused.form_signature_id
        ),
        Err(CommandError::Form(FormError::UnknownForm))
    ));

    let path = case.put("hipaa-later.pdf", PDF_BYTES);
    let signed = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "hipaa-signed-same-ms"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &path,
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "Alex Rivera",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: SECOND_PEER_IP,
        },
    )
    .unwrap();

    let after_signing = patient_forms(db, &reader, &case.books.patient_id).unwrap();
    assert_eq!(after_signing.missing_count, 2);
    assert!(matches!(
        &after_signing.forms[0].status,
        FormStatus::OnFile {
            form_signature_id,
            filed_from,
            ..
        } if form_signature_id == &signed.form_signature_id && filed_from == SECOND_PEER_IP
    ));
    let total_rows: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM form_signature WHERE patient_id = ?1",
            [&case.books.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(total_rows, 2);
}

#[test]
fn replacement_filing_orders_by_filed_at_then_position_and_excludes_entered_in_error_documents() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T16:00:00.000Z");
    let db = case.db();
    let first_path = case.put("fin-1.pdf", PDF_BYTES);
    let second_path = case.put("fin-2.pdf", PNG_BYTES);
    let first = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "fin-1"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &first_path,
            form_type: FormType::FinancialPolicy,
            signer_name: "First Signer",
            signer_person_id: None,
            signed_on: day("2026-04-14"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();
    let second = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "fin-2"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &second_path,
            form_type: FormType::FinancialPolicy,
            signer_name: "Second Signer",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: SECOND_PEER_IP,
        },
    )
    .unwrap();
    let reader = Reader {
        user_id: FRONT_DESK_USER,
    };
    let latest = patient_forms(db, &reader, &case.books.patient_id).unwrap();
    assert!(matches!(
        &latest.forms[1].status,
        FormStatus::OnFile {
            form_signature_id,
            signer_name,
            ..
        } if form_signature_id == &second.form_signature_id && signer_name == "Second Signer"
    ));

    db.conn()
        .execute(
            "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
            [&second.document_id],
        )
        .unwrap();
    let fallback = patient_forms(db, &reader, &case.books.patient_id).unwrap();
    assert_eq!(fallback.missing_count, 2);
    assert!(matches!(
        &fallback.forms[1].status,
        FormStatus::OnFile {
            form_signature_id,
            signer_name,
            ..
        } if form_signature_id == &first.form_signature_id && signer_name == "First Signer"
    ));
    assert!(matches!(
        signed_form_file(
            db,
            &reader,
            &case.books.patient_id,
            &second.form_signature_id
        ),
        Err(CommandError::Form(FormError::UnknownForm))
    ));

    db.conn()
        .execute(
            "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
            [&first.document_id],
        )
        .unwrap();
    let missing_again = patient_forms(db, &reader, &case.books.patient_id).unwrap();
    assert_eq!(missing_again.missing_count, 3);
    assert_eq!(missing_again.forms[1].status, FormStatus::Missing);
}

#[test]
fn chart_summary_and_day_book_gate_missing_forms_count_on_patient_view_and_honor_break_glass() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T15:00:00.000Z");
    let (other_patient, other_chart) = case.add_other_patient();
    let db = case.db();
    insert_prakari_chicago_office(db);
    insert_user(db, CHART_ONLY_USER, "Chart Only");
    create_role(
        db,
        "chart-only-bg",
        "Chart Only BG",
        &[Permission::ChartView, Permission::BreakglassUse],
    );
    assign_role(db, CHART_ONLY_USER, "chart-only-bg", Some(PRAKARI_OFFICE));
    insert_user(db, SCHEDULE_ONLY_USER, "Schedule Only");
    create_role(
        db,
        "sched-only",
        "Schedule Only",
        &[Permission::ScheduleView],
    );
    assign_role(db, SCHEDULE_ONLY_USER, "sched-only", Some(PRAKARI_OFFICE));
    insert_user(db, CHICAGO_PATIENT_VIEW_USER, "Chicago Patient Viewer");
    create_role(db, "pv-role", "Patient View", &[Permission::PatientView]);
    assign_role(
        db,
        CHICAGO_PATIENT_VIEW_USER,
        "sched-only",
        Some(PRAKARI_OFFICE),
    );
    assign_role(
        db,
        CHICAGO_PATIENT_VIEW_USER,
        "pv-role",
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    let p1_path = case.put("p1-fin.pdf", PDF_BYTES);
    file_signed_form(
        db,
        &req(FRONT_DESK_USER, "p1-fin"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &p1_path,
            form_type: FormType::FinancialPolicy,
            signer_name: "Primary Patient",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();

    record_hipaa_refusal(
        db,
        &req(FRONT_DESK_USER, "p2-hipaa"),
        &HipaaRefusal {
            patient_id: &other_patient,
            reason: HipaaRefusalReason::Emergency,
            note: None,
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();
    let p2_fin = case.put_on(&other_chart, "p2-fin.pdf", PDF_BYTES);
    file_signed_form(
        db,
        &req(FRONT_DESK_USER, "p2-fin"),
        &FormFiling {
            patient_id: &other_patient,
            relative_path: &p2_fin,
            form_type: FormType::FinancialPolicy,
            signer_name: "Other Patient",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();
    let p2_tx = case.put_on(&other_chart, "p2-tx.pdf", PNG_BYTES);
    file_signed_form(
        db,
        &req(FRONT_DESK_USER, "p2-tx"),
        &FormFiling {
            patient_id: &other_patient,
            relative_path: &p2_tx,
            form_type: FormType::TreatmentConsent,
            signer_name: "Other Patient",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();

    let full = chart_summary(
        db,
        &Reader {
            user_id: PRAKARI_ACTOR,
        },
        &case.books.chart_id,
    )
    .unwrap();
    assert_eq!(full.missing_forms_count, Some(2));
    let other_full = chart_summary(
        db,
        &Reader {
            user_id: PRAKARI_ACTOR,
        },
        &other_chart,
    )
    .unwrap();
    assert_eq!(other_full.missing_forms_count, Some(0));

    let withheld = chart_summary(
        db,
        &Reader {
            user_id: CHART_ONLY_USER,
        },
        &case.books.chart_id,
    )
    .unwrap();
    assert_eq!(withheld.missing_forms_count, None);

    breakglass::open_breakglass(
        db,
        &req(CHART_ONLY_USER, "bg-open"),
        &NewBreakglassUse {
            patient_id: &case.books.patient_id,
            reason_code: "emergency_care",
            note: "checking consent",
        },
    )
    .unwrap();
    let opened = chart_summary(
        db,
        &Reader {
            user_id: CHART_ONLY_USER,
        },
        &case.books.chart_id,
    )
    .unwrap();
    assert_eq!(opened.missing_forms_count, Some(2));
    let other_still_withheld = chart_summary(
        db,
        &Reader {
            user_id: CHART_ONLY_USER,
        },
        &other_chart,
    )
    .unwrap();
    assert_eq!(other_still_withheld.missing_forms_count, None);

    let operatory = "01JA0000000000000000000320";
    insert_prakari_operatory(db, operatory, PRAKARI_OFFICE);
    insert_prakari_provider_office(db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    for (provider_id, operatory_id) in [(None, Some(operatory)), (Some(PRAKARI_PROVIDER), None)] {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id,
                operatory_id,
                weekday: 3,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    let visit_day = day("2026-04-15");
    let slot_one = LocalRange {
        starts_local: Some("2026-04-15T09:00:00"),
        start_utc_offset: None,
        ends_local: Some("2026-04-15T09:30:00"),
        end_utc_offset: None,
    };
    let slot_two = LocalRange {
        starts_local: Some("2026-04-15T10:00:00"),
        start_utc_offset: None,
        ends_local: Some("2026-04-15T10:30:00"),
        end_utc_offset: None,
    };
    book_appointment(
        db,
        &req(PRAKARI_ACTOR, "book-p1"),
        &NewAppointment {
            patient_id: &case.books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: slot_one,
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: slot_one,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: slot_one,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    book_appointment(
        db,
        &req(PRAKARI_ACTOR, "book-p2"),
        &NewAppointment {
            patient_id: &other_patient,
            office_id: PRAKARI_OFFICE,
            visit: slot_two,
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: slot_two,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: slot_two,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let fd_book = day_book(
        db,
        &Reader {
            user_id: FRONT_DESK_USER,
        },
        PRAKARI_OFFICE,
        visit_day,
    )
    .unwrap();
    assert_eq!(fd_book.appointments.len(), 2);
    assert_eq!(fd_book.appointments[0].missing_forms_count, Some(2));
    assert_eq!(fd_book.appointments[1].missing_forms_count, Some(0));

    let sched_only_book = day_book(
        db,
        &Reader {
            user_id: SCHEDULE_ONLY_USER,
        },
        PRAKARI_OFFICE,
        visit_day,
    )
    .unwrap();
    assert_eq!(sched_only_book.appointments[0].missing_forms_count, None);
    assert_eq!(sched_only_book.appointments[1].missing_forms_count, None);

    let wrong_office_book = day_book(
        db,
        &Reader {
            user_id: CHICAGO_PATIENT_VIEW_USER,
        },
        PRAKARI_OFFICE,
        visit_day,
    )
    .unwrap();
    assert_eq!(wrong_office_book.appointments[0].missing_forms_count, None);
}

#[test]
fn billing_and_front_desk_read_intake_forms_without_reading_clinical_documents() {
    let mut case = Case::new();
    case.set_clock("2026-04-15T16:00:00.000Z");
    let (other_patient, other_chart) = case.add_other_patient();
    let db = case.db();
    let xray_path = case.put("clinical-xray.png", PNG_BYTES);
    let xray_id = register_document(
        db,
        &req(PRAKARI_ACTOR, "clinical-xray"),
        &NewDocument {
            chart_id: &case.books.chart_id,
            relative_path: &xray_path,
            kind: DocumentKind::Radiograph,
            teeth: &["14"],
            procedure_id: None,
            provider_id: None,
            acquired_on: Some(day("2026-04-15")),
        },
    )
    .unwrap();
    let form_path = case.put("hipaa.pdf", PDF_BYTES);
    let other_form_path = case.put_on(&other_chart, "other-hipaa.pdf", PDF_BYTES);
    let unfiled_a = case.put("a-new.pdf", PDF_BYTES);
    let unfiled_b = case.put("b-new.pdf", PDF_BYTES);

    let fd = Reader {
        user_id: FRONT_DESK_USER,
    };
    let bil = Reader {
        user_id: BILLING_USER,
    };
    assert_eq!(
        unfiled_form_files(db, &fd, &case.books.patient_id).unwrap(),
        vec![unfiled_a.clone(), unfiled_b.clone(), form_path.clone()]
    );
    assert_eq!(
        unfiled_form_files_up_to(db, &bil, &case.books.patient_id, 1)
            .unwrap()
            .len(),
        1
    );

    let filed = file_signed_form(
        db,
        &req(FRONT_DESK_USER, "fd-file"),
        &FormFiling {
            patient_id: &case.books.patient_id,
            relative_path: &form_path,
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "Alex Rivera",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: PEER_IP,
        },
    )
    .unwrap();
    let other_filed = file_signed_form(
        db,
        &req(BILLING_USER, "bil-file-other"),
        &FormFiling {
            patient_id: &other_patient,
            relative_path: &other_form_path,
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "Other Patient",
            signer_person_id: None,
            signed_on: day("2026-04-15"),
            filed_from: SECOND_PEER_IP,
        },
    )
    .unwrap();

    for reader in [fd, bil] {
        let fetched = signed_form_file(
            db,
            &reader,
            &case.books.patient_id,
            &filed.form_signature_id,
        )
        .unwrap();
        assert_eq!(fetched.bytes, PDF_BYTES);
        assert_eq!(fetched.media_type, "application/pdf");
        assert!(matches!(
            signed_form_file(db, &reader, &case.books.patient_id, &xray_id),
            Err(CommandError::Form(FormError::UnknownForm))
        ));
        assert!(matches!(
            signed_form_file(
                db,
                &reader,
                &case.books.patient_id,
                &other_filed.form_signature_id
            ),
            Err(CommandError::Form(FormError::UnknownForm))
        ));
        assert!(matches!(
            chart_documents(db, &reader, &case.books.chart_id),
            Err(CommandError::Forbidden {
                permission: Permission::ChartView
            })
        ));
        assert!(matches!(
            unregistered_files(db, &reader, &case.books.chart_id),
            Err(CommandError::Forbidden {
                permission: Permission::ChartView
            })
        ));
        assert!(matches!(
            document_file(db, &reader, &xray_id),
            Err(CommandError::Forbidden {
                permission: Permission::ChartView
            })
        ));
    }

    case.share.write(&form_path, b"tampered-bytes");
    let before_failed: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'signed_form_file' AND outcome = 'failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(matches!(
        signed_form_file(db, &bil, &case.books.patient_id, &filed.form_signature_id),
        Err(CommandError::Form(FormError::Document(
            DocumentError::ChecksumMismatch { .. }
        )))
    ));
    let after_failed: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'signed_form_file' AND outcome = 'failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(after_failed, before_failed + 1);
}
