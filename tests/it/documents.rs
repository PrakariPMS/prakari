use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::NaiveDate;
use prakari::chart_events::{self, StreamType};
use prakari::claims::{
    ClaimError, NewClaim, create_claim, create_claim_with_documents, submit_claim_clearinghouse,
    submit_claim_paper,
};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::documents::{
    DocumentError, DocumentKind, NewDocument, chart_documents, document_file, register_document,
    replay_document, stored_document, unregistered_files, unregistered_files_up_to,
    verify_document,
};
use prakari::sha256::sha256_hex;
use rusqlite::types::FromSql;

const CARRIER: &str = "01JA0000000000000000000200";
const PLAN: &str = "01JA0000000000000000000201";
const COVERAGE: &str = "01JA0000000000000000000202";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const BITEWING_BYTES: &[u8] = b"hello";
const BITEWING_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
const PANO_BYTES: &[u8] = b"panoramic";
const PANO_SHA256: &str = "13ea1198083b374de09553aeb373bde2b88fa48866b728c30a9c262c4ee19078";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Share {
        let root = std::env::temp_dir().join(format!(
            "prakari-documents-{}-{}",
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

    fn remove(&self, relative: &str) {
        fs::remove_file(self.root.join(relative)).unwrap();
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[derive(Default)]
struct Links<'a> {
    teeth: &'a [&'a str],
    procedure_id: Option<&'a str>,
    provider_id: Option<&'a str>,
    acquired_on: Option<NaiveDate>,
}

struct Case {
    books: Books,
    share: Share,
}

impl Case {
    fn db(&self) -> &Db {
        &self.books.db
    }

    fn chart_path(&self, file_name: &str) -> String {
        format!("{}/{file_name}", self.books.chart_id)
    }

    fn put(&self, file_name: &str, bytes: &[u8]) -> String {
        let path = self.chart_path(file_name);
        self.share.write(&path, bytes);
        path
    }

    fn register(&self, key: &str, relative_path: &str) -> Result<String, CommandError> {
        self.register_as(key, relative_path, DocumentKind::Other)
    }

    fn register_as(
        &self,
        key: &str,
        relative_path: &str,
        kind: DocumentKind,
    ) -> Result<String, CommandError> {
        self.register_linked(key, relative_path, kind, Links::default())
    }

    fn register_linked(
        &self,
        key: &str,
        relative_path: &str,
        kind: DocumentKind,
        links: Links,
    ) -> Result<String, CommandError> {
        register_document(
            self.db(),
            &request(key, "hash"),
            &NewDocument {
                chart_id: &self.books.chart_id,
                relative_path,
                kind,
                teeth: links.teeth,
                procedure_id: links.procedure_id,
                provider_id: links.provider_id,
                acquired_on: links.acquired_on,
            },
        )
    }

    fn linked_bitewing(&self, key: &str, links: Links) -> Result<String, CommandError> {
        let path = self.put("bitewing.png", BITEWING_BYTES);
        self.register_linked(key, &path, DocumentKind::Radiograph, links)
    }

    fn registered_bitewing(&self) -> String {
        let path = self.put("bitewing.png", BITEWING_BYTES);
        self.register("bitewing", &path).unwrap()
    }
}

fn case() -> Case {
    let mut books = books();
    let share = Share::new();
    books.db.set_share_root(share.root.clone());
    Case { books, share }
}

fn claim_case() -> (Case, String) {
    let case = case();
    let db = case.db();
    set_practice_fee(db, 20_000);
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'PPO', 'amount', 2000, 'percent', 80, 'unlimited')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    let subscriber = new_person(db, "subscriber", "Sam");
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        rusqlite::params![COVERAGE, case.books.chart_id, PLAN, subscriber],
    );
    file_billing_identifiers(db);
    let procedure_id = clinical::complete_procedure(
        db,
        &request("molar", "hash"),
        &CompletedProcedure {
            chart_id: &case.books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: Some("MOD"),
                region_kind: None,
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    (case, procedure_id)
}

fn claim_with_documents(
    case: &Case,
    key: &str,
    procedure_id: &str,
    document_ids: &[&str],
) -> Result<String, CommandError> {
    create_claim_with_documents(
        case.db(),
        &request(key, "hash"),
        &NewClaim {
            chart_id: &case.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[procedure_id],
        },
        document_ids,
    )
}

fn created_payload(db: &Db, claim_id: &str) -> String {
    chart_events::read_stream(db, StreamType::Claim, claim_id)
        .unwrap()
        .remove(0)
        .payload
}

fn at<T: FromSql>(db: &Db, payload: &str, path: &str) -> T {
    db.conn()
        .query_row("SELECT json_extract(?1, ?2)", [payload, path], |row| {
            row.get(0)
        })
        .unwrap()
}

fn attachment_count(db: &Db, payload: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT json_array_length(?1, '$.attachments')",
            [payload],
            |row| row.get(0),
        )
        .unwrap()
}

fn document_count(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM document")
}

#[test]
fn register_document_stores_the_relative_path_and_the_checksum_of_the_file_bytes() {
    let case = case();
    let path = case.put("bitewing.png", BITEWING_BYTES);
    let document_id = case.register("bitewing", &path).unwrap();
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.chart_id, case.books.chart_id);
    assert_eq!(stored.relative_path, path);
    assert_eq!(stored.checksum, BITEWING_SHA256);
    assert_eq!(stored.status, "registered");
}

#[test]
fn register_document_stores_no_blob_column_and_only_text_for_the_path_and_checksum() {
    let case = case();
    let document_id = case.registered_bitewing();
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM pragma_table_info('document') WHERE type NOT IN ('TEXT', 'INTEGER')"
        ),
        0
    );
    let kinds: (String, String) = case
        .db()
        .conn()
        .query_row(
            "SELECT typeof(relative_path), typeof(checksum) FROM document WHERE id = ?1",
            [&document_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(kinds, ("text".to_string(), "text".to_string()));
}

#[test]
fn register_document_appends_a_registered_event_naming_the_path_and_checksum_and_audits_it() {
    let case = case();
    let document_id = case.registered_bitewing();
    let events = chart_events::read_stream(case.db(), StreamType::Document, &document_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "registered");
    assert_eq!(events[0].chart_id, case.books.chart_id);
    assert_eq!(
        at::<String>(case.db(), &events[0].payload, "$.relative_path"),
        case.chart_path("bitewing.png")
    );
    assert_eq!(
        at::<String>(case.db(), &events[0].payload, "$.checksum"),
        BITEWING_SHA256
    );
    assert_eq!(
        count(
            case.db(),
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'register_document' \
                 AND outcome = 'success' AND target_id = '{document_id}' \
                 AND patient_id = '{}'",
                case.books.patient_id
            )
        ),
        1
    );
}

#[test]
fn register_document_checksums_each_file_by_its_own_bytes() {
    let case = case();
    let bitewing = case.registered_bitewing();
    let pano_path = case.put("pano.png", PANO_BYTES);
    let pano = case.register("pano", &pano_path).unwrap();
    let checksum = |id: &str| {
        stored_document(case.db(), &READER, id)
            .unwrap()
            .unwrap()
            .checksum
    };
    assert_eq!(checksum(&bitewing), BITEWING_SHA256);
    assert_eq!(checksum(&pano), PANO_SHA256);
}

fn assert_stored_matches_replay(case: &Case, document_id: &str, after: &str) {
    let stored = stored_document(case.db(), &READER, document_id).unwrap();
    assert!(stored.is_some(), "no stored document after {after}");
    assert_eq!(
        stored,
        replay_document(case.db(), &READER, document_id).unwrap(),
        "stored document differs from its replay after {after}"
    );
}

#[test]
fn the_document_row_equals_the_replay_of_its_stream_after_every_command() {
    let case = case();
    let bitewing = case.registered_bitewing();
    assert_stored_matches_replay(&case, &bitewing, "registering the bitewing");
    let pano_path = case.put("pano.png", PANO_BYTES);
    let pano = case.register("pano", &pano_path).unwrap();
    assert_stored_matches_replay(&case, &pano, "registering the pano");
    assert_stored_matches_replay(&case, &bitewing, "registering another document");
    assert_eq!(
        replay_document(case.db(), &READER, MISSING_ID).unwrap(),
        None
    );
}

#[test]
fn register_document_fails_for_a_path_that_is_not_on_the_share_and_writes_nothing() {
    let case = case();
    let result = case.register("missing", &case.chart_path("never-captured.png"));
    assert!(matches!(
        result,
        Err(CommandError::Document(DocumentError::FileUnreadable(_)))
    ));
    assert_eq!(document_count(case.db()), 0);
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM command WHERE operation = 'register_document'"
        ),
        0
    );
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'register_document' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn register_document_refuses_a_directory_in_place_of_a_file() {
    let case = case();
    let path = case.chart_path("folder");
    fs::create_dir_all(case.share.root.join(&path)).unwrap();
    assert!(matches!(
        case.register("directory", &path),
        Err(CommandError::Document(DocumentError::FileUnreadable(_)))
    ));
}

#[test]
fn register_document_refuses_the_same_path_a_second_time_and_keeps_the_first_row() {
    let case = case();
    let first = case.registered_bitewing();
    let before = stored_document(case.db(), &READER, &first)
        .unwrap()
        .unwrap();
    let result = case.register("again", &case.chart_path("bitewing.png"));
    match result {
        Err(CommandError::Document(DocumentError::AlreadyRegistered { document_id })) => {
            assert_eq!(document_id, first)
        }
        other => panic!("expected AlreadyRegistered, got {other:?}"),
    }
    assert_eq!(document_count(case.db()), 1);
    assert_eq!(
        stored_document(case.db(), &READER, &first)
            .unwrap()
            .unwrap(),
        before
    );
}

#[test]
fn the_identity_trigger_refuses_rewriting_path_checksum_or_moving_to_another_real_chart() {
    let case = case();
    let document_id = case.registered_bitewing();
    let other = case.put("other.png", PANO_BYTES);
    let (other_patient, _) = new_patient(case.db(), "grace", "Grace", "Hopper");
    let other_chart = office_chart(case.db(), &other_patient);
    for (column, value) in [
        ("relative_path", other.as_str()),
        ("checksum", PANO_SHA256),
        ("chart_id", other_chart.as_str()),
    ] {
        let refused = case
            .db()
            .conn()
            .execute(
                &format!("UPDATE document SET {column} = ?1 WHERE id = ?2"),
                [value, document_id.as_str()],
            )
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("document path and checksum are never rewritten"),
            "{column}: {refused}"
        );
    }
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.chart_id, case.books.chart_id);
    assert_eq!(stored.relative_path, case.chart_path("bitewing.png"));
    assert_eq!(stored.checksum, BITEWING_SHA256);
}

#[test]
fn register_document_replay_with_the_same_key_returns_the_stored_id_without_reading_the_share() {
    let case = case();
    let path = case.put("bitewing.png", BITEWING_BYTES);
    let first = case.register("bitewing", &path).unwrap();
    case.share.remove(&path);
    let replay = case.register("bitewing", &path).unwrap();
    assert_eq!(replay, first);
    assert_eq!(document_count(case.db()), 1);
}

#[test]
fn register_document_reusing_a_key_for_a_different_request_is_refused() {
    let case = case();
    let path = case.put("bitewing.png", BITEWING_BYTES);
    let other = case.put("other.png", PANO_BYTES);
    register_document(
        case.db(),
        &request("key", "hash-one"),
        &NewDocument {
            chart_id: &case.books.chart_id,
            relative_path: &path,
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    let result = register_document(
        case.db(),
        &request("key", "hash-two"),
        &NewDocument {
            chart_id: &case.books.chart_id,
            relative_path: &other,
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(document_count(case.db()), 1);
}

#[test]
fn verify_document_passes_while_the_file_bytes_are_unchanged() {
    let case = case();
    let document_id = case.registered_bitewing();
    verify_document(case.db(), &READER, &document_id).unwrap();
}

#[test]
fn verify_document_fails_when_the_file_bytes_change() {
    let case = case();
    let document_id = case.registered_bitewing();
    case.put("bitewing.png", b"changed");
    match verify_document(case.db(), &READER, &document_id) {
        Err(CommandError::Document(DocumentError::ChecksumMismatch { recorded, actual })) => {
            assert_eq!(recorded, BITEWING_SHA256);
            assert_ne!(actual, BITEWING_SHA256);
        }
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.checksum, BITEWING_SHA256);
}

#[test]
fn verify_document_fails_when_the_file_is_gone_from_the_share() {
    let case = case();
    let document_id = case.registered_bitewing();
    case.share.remove(&case.chart_path("bitewing.png"));
    assert!(matches!(
        verify_document(case.db(), &READER, &document_id),
        Err(CommandError::Document(DocumentError::FileUnreadable(_)))
    ));
}

#[test]
fn verify_document_for_an_unknown_document_fails() {
    let case = case();
    assert!(matches!(
        verify_document(case.db(), &READER, MISSING_ID),
        Err(CommandError::Document(DocumentError::UnknownDocument))
    ));
}

#[test]
fn register_document_refuses_paths_that_are_not_plain_relative_paths() {
    let case = case();
    let folder = case.books.chart_id.clone();
    case.put("bitewing.png", BITEWING_BYTES);
    let outside = Share::new();
    outside.write("secret.png", b"secret");
    let absolute = outside.root.join("secret.png").display().to_string();
    for (index, path) in [
        String::new(),
        "../secret.png".to_string(),
        format!("{folder}/../../secret.png"),
        format!("{folder}/../{folder}/bitewing.png"),
        "/etc/passwd".to_string(),
        absolute,
        "C:/Windows/system.ini".to_string(),
        format!("{folder}\\bitewing.png"),
        [folder.as_str(), "", "bitewing.png"].join("/"),
        format!("{folder}/./bitewing.png"),
        format!("{folder}/"),
    ]
    .iter()
    .enumerate()
    {
        let result = case.register(&format!("bad-{index}"), path);
        assert!(
            matches!(
                result,
                Err(CommandError::Document(
                    DocumentError::PathNotRelativeToShare
                ))
            ),
            "{path:?} gave {result:?}"
        );
    }
    assert_eq!(document_count(case.db()), 0);
}

#[test]
fn register_document_refuses_a_file_outside_the_chart_document_folder() {
    let case = case();
    case.share
        .write("someone-else/bitewing.png", BITEWING_BYTES);
    assert!(matches!(
        case.register("elsewhere", "someone-else/bitewing.png"),
        Err(CommandError::Document(
            DocumentError::PathOutsideChartFolder
        ))
    ));
    assert_eq!(document_count(case.db()), 0);
}

#[cfg(unix)]
#[test]
fn register_document_refuses_a_symlink_that_leads_out_of_the_share() {
    let case = case();
    let outside = Share::new();
    outside.write("secret.png", b"secret");
    fs::create_dir_all(case.share.root.join(&case.books.chart_id)).unwrap();
    std::os::unix::fs::symlink(
        &outside.root,
        case.share.root.join(case.chart_path("escape")),
    )
    .unwrap();
    assert!(matches!(
        case.register("symlink", &case.chart_path("escape/secret.png")),
        Err(CommandError::Document(DocumentError::PathEscapesShare))
    ));
    assert_eq!(document_count(case.db()), 0);
}

#[test]
fn register_document_without_a_configured_share_root_fails() {
    let books = books();
    let result = register_document(
        &books.db,
        &request("no-root", "hash"),
        &NewDocument {
            chart_id: &books.chart_id,
            relative_path: &format!("{}/bitewing.png", books.chart_id),
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(
            DocumentError::ShareRootNotConfigured
        ))
    ));
}

#[test]
fn register_document_refuses_an_unknown_chart_and_an_imported_chart() {
    let case = case();
    let unknown = register_document(
        case.db(),
        &request("unknown", "hash"),
        &NewDocument {
            chart_id: MISSING_ID,
            relative_path: "x/y.png",
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Document(DocumentError::Chart(_)))
    ));
    let imported = imported_chart(&case.books);
    case.share.write(&format!("{imported}/x.png"), b"x");
    let imported = register_document(
        case.db(),
        &request("imported", "hash"),
        &NewDocument {
            chart_id: &imported,
            relative_path: &format!("{imported}/x.png"),
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    );
    assert!(matches!(
        imported,
        Err(CommandError::Document(DocumentError::Chart(_)))
    ));
    assert_eq!(document_count(case.db()), 0);
}

#[test]
fn claim_created_with_a_document_freezes_its_id_path_and_checksum() {
    let (case, procedure_id) = claim_case();
    let document_id = case.registered_bitewing();
    let claim_id = claim_with_documents(&case, "claim", &procedure_id, &[&document_id]).unwrap();
    let payload = created_payload(case.db(), &claim_id);
    assert_eq!(attachment_count(case.db(), &payload), 1);
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].document_id"),
        document_id
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].checksum"),
        BITEWING_SHA256
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].relative_path"),
        case.chart_path("bitewing.png")
    );
}

#[test]
fn claim_still_names_the_same_document_id_and_checksum_after_submitted() {
    let (case, procedure_id) = claim_case();
    let document_id = case.registered_bitewing();
    let claim_id = claim_with_documents(&case, "claim", &procedure_id, &[&document_id]).unwrap();
    case.put("bitewing.png", b"changed after the claim was created");
    submit_claim_paper(case.db(), &request("submit", "hash"), &claim_id).unwrap();
    let events = chart_events::read_stream(case.db(), StreamType::Claim, &claim_id).unwrap();
    assert_eq!(events[1].event_type, "submitted");
    let payload = created_payload(case.db(), &claim_id);
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].document_id"),
        document_id
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].checksum"),
        BITEWING_SHA256
    );
    assert!(verify_document(case.db(), &READER, &document_id).is_err());
}

#[test]
fn clearinghouse_message_carries_the_attached_document_id_and_checksum() {
    let (case, procedure_id) = claim_case();
    let document_id = case.registered_bitewing();
    let claim_id = claim_with_documents(&case, "claim", &procedure_id, &[&document_id]).unwrap();
    submit_claim_clearinghouse(case.db(), &request("submit", "hash"), &claim_id).unwrap();
    let outbox: String = case
        .db()
        .conn()
        .query_row("SELECT payload FROM outbox_message", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        at::<String>(case.db(), &outbox, "$.claim.attachments[0].document_id"),
        document_id
    );
    assert_eq!(
        at::<String>(case.db(), &outbox, "$.claim.attachments[0].checksum"),
        BITEWING_SHA256
    );
}

#[test]
fn claim_attachments_keep_the_order_of_the_given_document_ids() {
    let (case, procedure_id) = claim_case();
    let bitewing = case.registered_bitewing();
    let pano_path = case.put("pano.png", PANO_BYTES);
    let pano = case.register("pano", &pano_path).unwrap();
    let claim_id =
        claim_with_documents(&case, "claim", &procedure_id, &[&pano, &bitewing]).unwrap();
    let payload = created_payload(case.db(), &claim_id);
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[0].document_id"),
        pano
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.attachments[1].document_id"),
        bitewing
    );
}

#[test]
fn create_claim_without_documents_still_freezes_an_empty_attachment_list() {
    let (case, procedure_id) = claim_case();
    let claim_id = create_claim(
        case.db(),
        &request("claim", "hash"),
        &NewClaim {
            chart_id: &case.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();
    let payload = created_payload(case.db(), &claim_id);
    assert_eq!(at::<String>(case.db(), &payload, "$.attachments"), "[]");
}

#[test]
fn claim_refuses_a_document_that_is_not_registered_and_creates_nothing() {
    let (case, procedure_id) = claim_case();
    let result = claim_with_documents(&case, "claim", &procedure_id, &[MISSING_ID]);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::UnknownDocument))
    ));
    assert_eq!(count(case.db(), "SELECT COUNT(*) FROM claim"), 0);
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'"
        ),
        0
    );
}

#[test]
fn claim_refuses_a_document_registered_on_another_chart() {
    let (case, procedure_id) = claim_case();
    let (other_patient, _) = new_patient(case.db(), "grace", "Grace", "Hopper");
    let other_chart = office_chart(case.db(), &other_patient);
    let path = format!("{other_chart}/bitewing.png");
    case.share.write(&path, BITEWING_BYTES);
    let document_id = register_document(
        case.db(),
        &request("other-chart", "hash"),
        &NewDocument {
            chart_id: &other_chart,
            relative_path: &path,
            kind: DocumentKind::Other,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    let result = claim_with_documents(&case, "claim", &procedure_id, &[&document_id]);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::DocumentOnAnotherChart))
    ));
    assert_eq!(count(case.db(), "SELECT COUNT(*) FROM claim"), 0);
}

#[test]
fn claim_refuses_a_document_entered_in_error() {
    let (case, procedure_id) = claim_case();
    let document_id = case.registered_bitewing();
    execute(
        case.db(),
        "UPDATE document SET status = 'entered_in_error' WHERE id = ?1",
        [&document_id],
    );
    let result = claim_with_documents(&case, "claim", &procedure_id, &[&document_id]);
    assert!(matches!(
        result,
        Err(CommandError::Claim(ClaimError::DocumentNotRegistered))
    ));
}

const PDF_BYTES: &[u8] = b"%PDF-1.7\n1 0 obj";
const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

fn row_kind_and_media_type(db: &Db, document_id: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT kind, media_type FROM document WHERE id = ?1",
            [document_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn registered_payload(case: &Case, document_id: &str) -> String {
    chart_events::read_stream(case.db(), StreamType::Document, document_id)
        .unwrap()
        .remove(0)
        .payload
}

#[test]
fn registering_a_pdf_as_a_form_stores_kind_and_media_type_in_the_row_and_the_event() {
    let case = case();
    let path = case.put("intake.pdf", PDF_BYTES);
    let document_id = case
        .register_as("intake", &path, DocumentKind::Form)
        .unwrap();
    assert_eq!(
        row_kind_and_media_type(case.db(), &document_id),
        ("form".to_string(), "application/pdf".to_string())
    );
    let payload = registered_payload(&case, &document_id);
    assert_eq!(at::<String>(case.db(), &payload, "$.kind"), "form");
    assert_eq!(
        at::<String>(case.db(), &payload, "$.media_type"),
        "application/pdf"
    );
    assert_eq!(at::<String>(case.db(), &payload, "$.relative_path"), path);
    assert_stored_matches_replay(&case, &document_id, "registering the pdf");
}

#[test]
fn replay_restores_each_documents_own_kind_and_media_type() {
    let case = case();
    let pdf_path = case.put("intake.pdf", PDF_BYTES);
    let png_path = case.put("xray.png", &PNG_MAGIC);
    let pdf = case
        .register_as("pdf", &pdf_path, DocumentKind::Form)
        .unwrap();
    let png = case
        .register_as("png", &png_path, DocumentKind::Radiograph)
        .unwrap();
    let replayed_pdf = replay_document(case.db(), &READER, &pdf).unwrap().unwrap();
    let replayed_png = replay_document(case.db(), &READER, &png).unwrap().unwrap();
    assert_eq!(replayed_pdf.kind, "form");
    assert_eq!(replayed_pdf.media_type, "application/pdf");
    assert_eq!(replayed_png.kind, "radiograph");
    assert_eq!(replayed_png.media_type, "image/png");
    assert_stored_matches_replay(&case, &pdf, "registering two documents");
    assert_stored_matches_replay(&case, &png, "registering two documents");
}

#[test]
fn every_document_kind_round_trips_through_the_row_and_the_event() {
    let case = case();
    let expected = [
        (DocumentKind::Radiograph, "radiograph"),
        (DocumentKind::Photo, "photo"),
        (DocumentKind::Scan, "scan"),
        (DocumentKind::Form, "form"),
        (DocumentKind::PerioChart, "perio_chart"),
        (DocumentKind::Narrative, "narrative"),
        (DocumentKind::InsuranceCard, "insurance_card"),
        (DocumentKind::Cbct, "cbct"),
        (DocumentKind::Other, "other"),
    ];
    assert_eq!(
        DocumentKind::ALL.map(DocumentKind::as_str),
        expected.map(|(_, text)| text)
    );
    for (kind, text) in expected {
        let path = case.put(&format!("{text}.pdf"), PDF_BYTES);
        let document_id = case.register_as(text, &path, kind).unwrap();
        assert_eq!(row_kind_and_media_type(case.db(), &document_id).0, text);
        let payload = registered_payload(&case, &document_id);
        assert_eq!(at::<String>(case.db(), &payload, "$.kind"), text);
        assert_stored_matches_replay(&case, &document_id, text);
    }
}

#[test]
fn the_schema_refuses_a_document_kind_outside_the_list_and_an_empty_media_type() {
    let case = case();
    let document_id = case.registered_bitewing();
    let event_id = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap()
        .last_event_id;
    let insert_with_teeth = |kind: &str, media_type: &str, path: &str, teeth: &str| {
        case.db().conn().execute(
            "INSERT INTO document \
             (id, chart_id, relative_path, checksum, kind, media_type, status, teeth, last_event_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'registered', ?7, ?8)",
            rusqlite::params![
                path,
                case.books.chart_id,
                path,
                BITEWING_SHA256,
                kind,
                media_type,
                teeth,
                event_id
            ],
        )
    };
    let insert =
        |kind: &str, media_type: &str, path: &str| insert_with_teeth(kind, media_type, path, "[]");
    assert!(insert_with_teeth("form", "text/plain", "t1", "{}").is_err());
    assert!(insert_with_teeth("form", "text/plain", "t2", "not json").is_err());
    assert!(insert("xray", "text/plain", "a").is_err());
    assert!(insert("", "text/plain", "b").is_err());
    assert!(insert("form", "", "c").is_err());
    assert!(insert("form", "text/plain", "d").is_ok());
    assert!(
        case.db()
            .conn()
            .execute(
                "UPDATE document SET kind = 'xray' WHERE id = ?1",
                [&document_id]
            )
            .is_err()
    );
}

fn media_type_of(case: &Case, name: &str, bytes: &[u8]) -> String {
    let path = case.put(name, bytes);
    let document_id = case.register(&format!("media-{name}"), &path).unwrap();
    let row = row_kind_and_media_type(case.db(), &document_id).1;
    let payload = registered_payload(case, &document_id);
    assert_eq!(at::<String>(case.db(), &payload, "$.media_type"), row);
    row
}

#[test]
fn media_type_comes_from_the_file_bytes_not_from_the_name() {
    let case = case();
    assert_eq!(media_type_of(&case, "xray.pdf", &PNG_MAGIC), "image/png");
    assert_eq!(media_type_of(&case, "notes.png", b"hello"), "text/plain");
    assert_eq!(
        media_type_of(&case, "form.txt", PDF_BYTES),
        "application/pdf"
    );
}

#[test]
fn a_file_of_plain_utf8_text_is_text_plain() {
    let case = case();
    assert_eq!(
        media_type_of(&case, "ascii.dat", b"plain words"),
        "text/plain"
    );
    assert_eq!(
        media_type_of(&case, "layout.dat", b"one\ttwo\r\nthree\x0Cfour\n"),
        "text/plain"
    );
    assert_eq!(
        media_type_of(
            &case,
            "accents.dat",
            "caf\u{e9} \u{4e2d}\u{6587}".as_bytes()
        ),
        "text/plain"
    );
}

#[test]
fn a_file_with_a_disallowed_control_byte_is_octet_stream() {
    let case = case();
    assert_eq!(
        media_type_of(&case, "low.dat", &[0x01, 0x02]),
        "application/octet-stream"
    );
    assert_eq!(
        media_type_of(&case, "nul.dat", b"abc\0def"),
        "application/octet-stream"
    );
    assert_eq!(
        media_type_of(&case, "escape.dat", b"abc\x1bdef"),
        "application/octet-stream"
    );
    assert_eq!(
        media_type_of(&case, "delete.dat", b"abc\x7fdef"),
        "application/octet-stream"
    );
}

#[test]
fn a_file_of_invalid_utf8_is_octet_stream() {
    let case = case();
    assert_eq!(
        media_type_of(&case, "bad.txt", &[0xC3, 0x28]),
        "application/octet-stream"
    );
}

#[test]
fn an_empty_file_is_octet_stream() {
    let case = case();
    assert_eq!(
        media_type_of(&case, "empty.txt", &[]),
        "application/octet-stream"
    );
}

#[test]
fn text_that_starts_with_bm_is_text_plain_and_a_real_bmp_header_is_image_bmp() {
    let case = case();
    assert_eq!(
        media_type_of(&case, "invoice.bmp", b"BMW invoice"),
        "text/plain"
    );
    assert_eq!(media_type_of(&case, "short.bmp", b"BM"), "text/plain");
    let mut header = b"BM".to_vec();
    header.extend_from_slice(&[0x36, 0x10, 0x0E, 0x00, 0, 0, 0, 0, 0x36, 0, 0, 0]);
    assert_eq!(media_type_of(&case, "real.bmp", &header), "image/bmp");
    let mut short_header = b"BM".to_vec();
    short_header.extend_from_slice(&[0; 10]);
    assert_eq!(
        media_type_of(&case, "twelve.bmp", &short_header),
        "application/octet-stream"
    );
    let mut reserved_in_use = b"BM".to_vec();
    reserved_in_use.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(
        media_type_of(&case, "reserved.bmp", &reserved_in_use),
        "application/octet-stream"
    );
}

#[test]
fn media_type_is_detected_from_the_same_bytes_that_are_checksummed() {
    let case = case();
    let path = case.put("scan.pdf", PDF_BYTES);
    let document_id = case.register("scan", &path).unwrap();
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.media_type, "application/pdf");
    assert_eq!(stored.checksum, prakari::sha256::sha256_hex(PDF_BYTES));
}

#[test]
fn replay_returns_the_registered_checksum_and_media_type_after_the_file_changes_or_disappears() {
    let case = case();
    let path = case.put("intake.pdf", PDF_BYTES);
    let document_id = case
        .register_as("intake", &path, DocumentKind::Form)
        .unwrap();
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    case.put("intake.pdf", &PNG_MAGIC);
    let after_overwrite = replay_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        after_overwrite.checksum,
        prakari::sha256::sha256_hex(PDF_BYTES)
    );
    assert_eq!(after_overwrite.media_type, "application/pdf");
    assert_eq!(after_overwrite, stored);
    case.share.remove(&path);
    let after_delete = replay_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_delete, stored);
}

#[test]
fn kind_and_media_type_are_not_blocked_by_the_identity_trigger() {
    let case = case();
    let document_id = case.registered_bitewing();
    execute(
        case.db(),
        "UPDATE document SET kind = 'scan', media_type = 'image/png' WHERE id = ?1",
        [&document_id],
    );
    assert_eq!(
        row_kind_and_media_type(case.db(), &document_id),
        ("scan".to_string(), "image/png".to_string())
    );
}

#[test]
fn the_schema_has_no_image_table_index_trigger_stream_type_or_chart_column() {
    let case = case();
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'image' OR name LIKE 'image\\_%' ESCAPE '\\'"
        ),
        0
    );
    for name in [
        "document_chart",
        "document_last_event",
        "document_identity_never_changes",
    ] {
        assert_eq!(
            count(
                case.db(),
                &format!("SELECT COUNT(*) FROM sqlite_master WHERE name = '{name}'")
            ),
            1,
            "{name}"
        );
    }
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM pragma_table_info('chart') WHERE name = 'image_folder'"
        ),
        0
    );
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM pragma_table_info('chart') WHERE name = 'document_folder'"
        ),
        1
    );
    let document_id = case.registered_bitewing();
    let insert_event = |stream_type: &str| {
        case.db().conn().execute(
            "INSERT INTO chart_event \
             (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
              payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
             SELECT 'probe', chart_id, ?1, 'probe', 1, 999999, type, schema_version, payload, \
                    recorded_at, user_id, command_id, hash_alg, NULL, 'probe-hash' \
             FROM chart_event WHERE stream_id = ?2",
            rusqlite::params![stream_type, document_id],
        )
    };
    let refused = insert_event("image").unwrap_err().to_string();
    assert!(refused.contains("CHECK constraint failed"), "{refused}");
    assert_eq!(insert_event("document").unwrap(), 1);
}

fn molar_procedure(case: &Case) -> String {
    complete_on(
        case.db(),
        "molar",
        &case.books.chart_id,
        CODE,
        date("2025-03-10"),
    )
}

fn acquired_day() -> NaiveDate {
    date("2025-03-17")
}

fn first_event_payload(case: &Case, document_id: &str) -> String {
    chart_events::read_stream(case.db(), StreamType::Document, document_id)
        .unwrap()
        .remove(0)
        .payload
}

fn assert_nothing_registered(case: &Case) {
    assert_eq!(document_count(case.db()), 0);
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'document'"
        ),
        0
    );
}

fn fully_linked(case: &Case, procedure_id: &str) -> Result<String, CommandError> {
    case.linked_bitewing(
        "linked",
        Links {
            teeth: &["30", "31"],
            procedure_id: Some(procedure_id),
            provider_id: Some(PRAKARI_OTHER_PROVIDER),
            acquired_on: Some(acquired_day()),
        },
    )
}

#[test]
fn a_registered_document_stores_its_teeth_procedure_provider_and_acquisition_day() {
    let case = case();
    insert_prakari_provider(case.db(), PRAKARI_OTHER_PROVIDER);
    let procedure_id = molar_procedure(&case);
    let document_id = fully_linked(&case, &procedure_id).unwrap();
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.teeth, vec!["30".to_string(), "31".to_string()]);
    assert_eq!(stored.procedure_id, Some(procedure_id.clone()));
    assert_eq!(stored.provider_id, Some(PRAKARI_OTHER_PROVIDER.to_string()));
    assert_eq!(stored.acquired_on, Some(acquired_day()));
    let payload = first_event_payload(&case, &document_id);
    assert_eq!(
        at::<String>(case.db(), &payload, "$.teeth"),
        r#"["30","31"]"#
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.procedure_id"),
        procedure_id
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.provider_id"),
        PRAKARI_OTHER_PROVIDER
    );
    assert_eq!(
        at::<String>(case.db(), &payload, "$.acquired_on"),
        "2025-03-17"
    );
}

#[test]
fn a_document_registered_without_links_reads_empty_teeth_and_null_links() {
    let case = case();
    let document_id = case.registered_bitewing();
    let stored = stored_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert!(stored.teeth.is_empty());
    assert_eq!(stored.procedure_id, None);
    assert_eq!(stored.provider_id, None);
    assert_eq!(stored.acquired_on, None);
    let payload = first_event_payload(&case, &document_id);
    for field in ["teeth", "procedure_id", "provider_id", "acquired_on"] {
        assert_eq!(
            at::<Option<String>>(case.db(), &payload, &format!("$.{field}")),
            None,
            "{field} should read null"
        );
    }
}

#[test]
fn the_linked_document_row_equals_the_replay_of_its_stream() {
    let case = case();
    insert_prakari_provider(case.db(), PRAKARI_OTHER_PROVIDER);
    let procedure_id = molar_procedure(&case);
    let document_id = fully_linked(&case, &procedure_id).unwrap();
    assert_stored_matches_replay(&case, &document_id, "registering with links");
    let replayed = replay_document(case.db(), &READER, &document_id)
        .unwrap()
        .unwrap();
    assert_eq!(replayed.teeth, vec!["30".to_string(), "31".to_string()]);
    assert_eq!(replayed.procedure_id, Some(procedure_id));
    assert_eq!(
        replayed.provider_id,
        Some(PRAKARI_OTHER_PROVIDER.to_string())
    );
    assert_eq!(replayed.acquired_on, Some(acquired_day()));
}

#[test]
fn the_acquisition_day_is_stored_as_the_office_day_given_without_zone_conversion() {
    let case = case();
    let document_id = case
        .linked_bitewing(
            "late",
            Links {
                acquired_on: Some(acquired_day()),
                ..Links::default()
            },
        )
        .unwrap();
    let text: String = case
        .db()
        .conn()
        .query_row(
            "SELECT acquired_on FROM document WHERE id = ?1",
            [&document_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(text, "2025-03-17");
}

#[test]
fn a_procedure_on_another_chart_is_refused_and_nothing_is_registered() {
    let case = case();
    let (other_patient, _) = new_patient(case.db(), "grace", "Grace", "Hopper");
    let other_chart = office_chart(case.db(), &other_patient);
    let foreign = complete_on(case.db(), "foreign", &other_chart, CODE, date("2025-03-11"));
    let result = case.linked_bitewing(
        "linked",
        Links {
            procedure_id: Some(&foreign),
            ..Links::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(
            DocumentError::ProcedureOnAnotherChart
        ))
    ));
    assert_nothing_registered(&case);
}

#[test]
fn a_procedure_entered_in_error_is_refused_and_nothing_is_registered() {
    let case = case();
    let procedure_id = molar_procedure(&case);
    clinical_corrections::enter_in_error(
        case.db(),
        &request("error", "hash"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong tooth",
    )
    .unwrap();
    let result = case.linked_bitewing(
        "linked",
        Links {
            procedure_id: Some(&procedure_id),
            ..Links::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(
            DocumentError::ProcedureEnteredInError
        ))
    ));
    assert_nothing_registered(&case);
}

#[test]
fn an_unknown_procedure_is_refused_and_nothing_is_registered() {
    let case = case();
    let result = case.linked_bitewing(
        "linked",
        Links {
            procedure_id: Some(MISSING_ID),
            ..Links::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(DocumentError::UnknownProcedure))
    ));
    assert_nothing_registered(&case);
}

#[test]
fn an_unknown_provider_is_refused_and_nothing_is_registered() {
    let case = case();
    let result = case.linked_bitewing(
        "linked",
        Links {
            provider_id: Some(MISSING_ID),
            ..Links::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(DocumentError::UnknownProvider))
    ));
    assert_nothing_registered(&case);
}

#[test]
fn a_blank_tooth_is_refused_and_nothing_is_registered() {
    let case = case();
    let result = case.linked_bitewing(
        "linked",
        Links {
            teeth: &["30", "  "],
            ..Links::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Document(DocumentError::BlankTooth))
    ));
    assert_nothing_registered(&case);
}

#[test]
fn a_linked_registration_is_audited_once_against_the_patient() {
    let case = case();
    insert_prakari_provider(case.db(), PRAKARI_OTHER_PROVIDER);
    let procedure_id = molar_procedure(&case);
    let document_id = fully_linked(&case, &procedure_id).unwrap();
    assert_eq!(
        count(
            case.db(),
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'register_document' \
                 AND outcome = 'success' AND target_id = '{document_id}' \
                 AND patient_id = '{}'",
                case.books.patient_id
            )
        ),
        1
    );
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'register_document'"
        ),
        1
    );
}

#[test]
fn the_document_link_indexes_sit_on_their_own_columns() {
    let case = case();
    for (index, column) in [
        ("document_procedure", "procedure_id"),
        ("document_provider", "provider_id"),
    ] {
        let columns: Vec<String> = case
            .db()
            .conn()
            .prepare(
                "SELECT info.name FROM pragma_index_list('document') AS list \
                 JOIN pragma_index_info(list.name) AS info WHERE list.name = ?1 \
                 ORDER BY info.seqno",
            )
            .unwrap()
            .query_map([index], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(columns, vec![column.to_string()], "{index}");
    }
}

const SECRET_BYTES: &[u8] = b"patient secret";

fn forge_document_row(case: &Case, relative_path: &str, bytes: &[u8]) -> String {
    let registered = case.registered_bitewing();
    let forged = "01JA0000000000000000000F01";
    execute(
        case.db(),
        "INSERT INTO document (id, chart_id, relative_path, checksum, kind, media_type, status, \
                               teeth, last_event_id) \
         SELECT ?1, chart_id, ?2, ?3, kind, 'image/png', status, '[]', last_event_id \
         FROM document WHERE id = ?4",
        rusqlite::params![forged, relative_path, sha256_hex(bytes), registered],
    );
    forged.to_string()
}

fn file_audit_rows(case: &Case, outcome: &str) -> i64 {
    count(
        case.db(),
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'document_file' AND outcome = '{outcome}' \
             AND patient_id = '{}'",
            case.books.patient_id
        ),
    )
}

#[test]
fn document_file_returns_the_registered_bytes_with_the_stored_media_type_and_audits_once() {
    let case = case();
    let document_id = case.registered_bitewing();
    let file = document_file(case.db(), &READER, &document_id).unwrap();
    assert_eq!(file.bytes, BITEWING_BYTES);
    assert_eq!(file.media_type, "text/plain");
    assert_eq!(file_audit_rows(&case, "success"), 1);
    document_file(case.db(), &READER, &document_id).unwrap();
    assert_eq!(file_audit_rows(&case, "success"), 2);
}

#[test]
fn document_file_refuses_changed_bytes_and_audits_the_view_as_failed() {
    let case = case();
    let document_id = case.registered_bitewing();
    case.put("bitewing.png", b"changed");
    match document_file(case.db(), &READER, &document_id) {
        Err(CommandError::Document(DocumentError::ChecksumMismatch { recorded, .. })) => {
            assert_eq!(recorded, BITEWING_SHA256);
        }
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }
    assert_eq!(file_audit_rows(&case, "failed"), 1);
    assert_eq!(file_audit_rows(&case, "success"), 0);
}

#[test]
fn document_file_refuses_a_file_gone_from_the_share_and_audits_the_view_as_failed() {
    let case = case();
    let document_id = case.registered_bitewing();
    case.share.remove(&case.chart_path("bitewing.png"));
    assert!(matches!(
        document_file(case.db(), &READER, &document_id),
        Err(CommandError::Document(DocumentError::FileUnreadable(_)))
    ));
    assert_eq!(file_audit_rows(&case, "failed"), 1);
}

#[test]
fn document_file_for_an_unknown_document_is_refused_without_a_file_audit_row() {
    let case = case();
    assert!(matches!(
        document_file(case.db(), &READER, MISSING_ID),
        Err(CommandError::Document(DocumentError::UnknownDocument))
    ));
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'document_file'"
        ),
        0
    );
}

#[test]
fn document_file_refuses_a_stored_path_that_climbs_out_of_the_share() {
    let case = case();
    let outside = case.share.root.with_file_name(format!(
        "{}-outside",
        case.share.root.file_name().unwrap().to_str().unwrap()
    ));
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.png"), SECRET_BYTES).unwrap();
    let climbing = format!(
        "{}/../../{}-outside/secret.png",
        case.books.chart_id,
        case.share.root.file_name().unwrap().to_str().unwrap()
    );
    let forged = forge_document_row(&case, &climbing, SECRET_BYTES);
    let refused = document_file(case.db(), &READER, &forged);
    fs::remove_dir_all(&outside).unwrap();
    assert!(
        matches!(
            refused,
            Err(CommandError::Document(DocumentError::PathEscapesShare))
        ),
        "{refused:?}"
    );
    assert_eq!(file_audit_rows(&case, "failed"), 1);
}

#[cfg(unix)]
#[test]
fn document_file_refuses_a_symlink_that_points_out_of_the_share() {
    let case = case();
    let outside = Share::new();
    outside.write("secret.png", SECRET_BYTES);
    let folder = case.share.root.join(&case.books.chart_id);
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(outside.root.join("secret.png"), folder.join("link.png")).unwrap();
    std::os::unix::fs::symlink(&outside.root, folder.join("linked-folder")).unwrap();
    for name in ["link.png", "linked-folder/secret.png"] {
        execute(
            case.db(),
            "DELETE FROM document WHERE id LIKE '01JA0000000000000000000F%'",
            [],
        );
        let forged = forge_document_row(
            &case,
            &format!("{}/{name}", case.books.chart_id),
            SECRET_BYTES,
        );
        let refused = document_file(case.db(), &READER, &forged);
        assert!(
            matches!(
                refused,
                Err(CommandError::Document(DocumentError::PathEscapesShare))
            ),
            "{name}: {refused:?}"
        );
        execute(
            case.db(),
            "DELETE FROM document WHERE id LIKE '01JA0000000000000000000F%'",
            [],
        );
    }
}

#[test]
fn unregistered_files_lists_only_regular_files_not_yet_registered_in_name_order() {
    let case = case();
    let registered = case.put("bitewing.png", BITEWING_BYTES);
    let pano = case.put("pano.png", PANO_BYTES);
    let ahead = case.put("a-first.png", b"first");
    fs::create_dir_all(case.share.root.join(case.chart_path("subfolder"))).unwrap();
    case.register("bitewing", &registered).unwrap();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        vec![ahead, pano]
    );
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'unregistered_files' AND outcome = 'success'"
        ),
        1
    );
}

#[cfg(unix)]
#[test]
fn unregistered_files_leaves_out_links_to_files_and_folders_wherever_they_point() {
    let case = case();
    let outside = Share::new();
    outside.write("secret.png", SECRET_BYTES);
    let kept = case.put("pano.png", PANO_BYTES);
    std::os::unix::fs::symlink(
        outside.root.join("secret.png"),
        case.share.root.join(case.chart_path("link.png")),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        case.share.root.join(&kept),
        case.share.root.join(case.chart_path("inside.png")),
    )
    .unwrap();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        vec![kept]
    );
}

#[test]
fn unregistered_files_is_empty_when_the_patient_has_no_folder_yet() {
    let case = case();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn unregistered_files_for_an_unknown_chart_is_refused() {
    let case = case();
    assert!(matches!(
        unregistered_files(case.db(), &READER, MISSING_ID),
        Err(CommandError::Document(DocumentError::Chart(
            prakari::clinical::ClinicalError::UnknownChart
        )))
    ));
}

#[test]
fn chart_documents_lists_the_latest_registration_first_with_its_links_and_audits_once() {
    let case = case();
    let first = case.put("bitewing.png", BITEWING_BYTES);
    let second = case.put("pano.png", PANO_BYTES);
    let day = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
    let first_id = case
        .register_linked(
            "first",
            &first,
            DocumentKind::Radiograph,
            Links {
                teeth: &["14", "15"],
                provider_id: Some(PRAKARI_PROVIDER),
                acquired_on: Some(day),
                ..Links::default()
            },
        )
        .unwrap();
    let second_id = case
        .register_as("second", &second, DocumentKind::Photo)
        .unwrap();
    let listed = chart_documents(case.db(), &READER, &case.books.chart_id).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|document| document.id.as_str())
            .collect::<Vec<_>>(),
        vec![second_id.as_str(), first_id.as_str()]
    );
    assert_eq!(listed[1].kind, "radiograph");
    assert_eq!(listed[1].teeth, vec!["14", "15"]);
    assert_eq!(listed[1].acquired_on, Some(day));
    assert_eq!(
        listed[1].provider_name.as_deref(),
        Some(provider_name(case.db()).as_str())
    );
    assert_eq!(listed[0].provider_name, None);
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'chart_documents' AND outcome = 'success'"
        ),
        1
    );
}

fn provider_name(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [PRAKARI_PROVIDER],
            |row| row.get(0),
        )
        .unwrap()
}

const NEIGHBOUR_SUFFIX: &str = "X";

fn neighbour_path(case: &Case, file_name: &str) -> String {
    format!("{}{NEIGHBOUR_SUFFIX}/{file_name}", case.books.chart_id)
}

fn neighbour_file(case: &Case, file_name: &str, bytes: &[u8]) -> PathBuf {
    let path = neighbour_path(case, file_name);
    case.share.write(&path, bytes);
    case.share.root.join(path)
}

fn assert_outside_chart_folder<T: std::fmt::Debug>(refused: Result<T, CommandError>) {
    assert!(
        matches!(
            refused,
            Err(CommandError::Document(
                DocumentError::PathOutsideChartFolder
            ))
        ),
        "{refused:?}"
    );
}

#[cfg(unix)]
fn replace_with_link(case: &Case, file_name: &str, target: PathBuf) {
    let link = case.share.root.join(case.chart_path(file_name));
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(unix)]
#[test]
fn a_file_linked_from_the_chart_folder_into_a_neighbouring_folder_is_not_listed() {
    let case = case();
    let kept = case.put("pano.png", PANO_BYTES);
    let target = neighbour_file(&case, "secret.png", SECRET_BYTES);
    std::os::unix::fs::symlink(target, case.share.root.join(case.chart_path("link.png"))).unwrap();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        vec![kept]
    );
}

#[cfg(unix)]
#[test]
fn register_document_refuses_a_file_linked_into_a_neighbouring_folder_that_shares_the_name_prefix()
{
    let case = case();
    case.put("pano.png", PANO_BYTES);
    let target = neighbour_file(&case, "secret.png", SECRET_BYTES);
    std::os::unix::fs::symlink(target, case.share.root.join(case.chart_path("link.png"))).unwrap();
    assert_outside_chart_folder(case.register("linked", &case.chart_path("link.png")));
    assert_eq!(document_count(case.db()), 0);
    assert_eq!(
        count(
            case.db(),
            "SELECT COUNT(*) FROM audit_event WHERE action = 'register_document' AND outcome = 'failed'"
        ),
        1
    );
}

#[cfg(unix)]
#[test]
fn document_file_refuses_a_registered_file_replaced_by_a_link_into_a_neighbouring_folder() {
    let case = case();
    let document_id = case.registered_bitewing();
    let target = neighbour_file(&case, "same.png", BITEWING_BYTES);
    replace_with_link(&case, "bitewing.png", target);
    assert_outside_chart_folder(document_file(case.db(), &READER, &document_id));
    assert_eq!(file_audit_rows(&case, "failed"), 1);
    assert_eq!(file_audit_rows(&case, "success"), 0);
}

#[cfg(unix)]
#[test]
fn verify_document_refuses_a_registered_file_replaced_by_a_link_into_a_neighbouring_folder() {
    let case = case();
    let document_id = case.registered_bitewing();
    let target = neighbour_file(&case, "same.png", BITEWING_BYTES);
    replace_with_link(&case, "bitewing.png", target);
    assert_outside_chart_folder(verify_document(case.db(), &READER, &document_id));
}

#[cfg(unix)]
#[test]
fn a_folder_linked_from_the_chart_folder_into_a_neighbouring_folder_is_not_listed_registered_or_read()
 {
    let case = case();
    case.put("kept/scan.png", BITEWING_BYTES);
    let document_id = case
        .register("scan", &case.chart_path("kept/scan.png"))
        .unwrap();
    neighbour_file(&case, "dir/scan.png", BITEWING_BYTES);
    neighbour_file(&case, "dir/other.png", PANO_BYTES);
    let folder = case.share.root.join(case.chart_path("kept"));
    fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(case.share.root.join(neighbour_path(&case, "dir")), &folder)
        .unwrap();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        Vec::<String>::new()
    );
    assert_outside_chart_folder(case.register("other", &case.chart_path("kept/other.png")));
    assert_outside_chart_folder(document_file(case.db(), &READER, &document_id));
    assert_eq!(file_audit_rows(&case, "failed"), 1);
}

#[test]
fn a_file_in_a_nested_subfolder_of_the_chart_folder_is_listed_registered_and_served() {
    let case = case();
    let path = case.put("studies/2026/pano.png", PANO_BYTES);
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        vec![path.clone()]
    );
    let document_id = case.register("nested", &path).unwrap();
    assert_eq!(
        document_file(case.db(), &READER, &document_id)
            .unwrap()
            .bytes,
        PANO_BYTES
    );
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        Vec::<String>::new()
    );
}

#[cfg(unix)]
#[test]
fn a_link_that_stays_inside_the_chart_folder_is_not_listed_but_still_registers_and_serves() {
    let case = case();
    case.put("real/pano.png", PANO_BYTES);
    std::os::unix::fs::symlink(
        case.share.root.join(case.chart_path("real")),
        case.share.root.join(case.chart_path("alias")),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        case.share.root.join(case.chart_path("real/pano.png")),
        case.share.root.join(case.chart_path("pano-link.png")),
    )
    .unwrap();
    assert_eq!(
        unregistered_files(case.db(), &READER, &case.books.chart_id).unwrap(),
        vec![case.chart_path("real/pano.png")]
    );
    let document_id = case
        .register("alias", &case.chart_path("alias/pano.png"))
        .unwrap();
    assert_eq!(
        document_file(case.db(), &READER, &document_id)
            .unwrap()
            .bytes,
        PANO_BYTES
    );
}

#[cfg(unix)]
fn link_chart_folder_to_neighbour(case: &Case) {
    let folder = case.share.root.join(&case.books.chart_id);
    fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(
        case.share
            .root
            .join(format!("{}{NEIGHBOUR_SUFFIX}", case.books.chart_id)),
        folder,
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn a_chart_folder_that_is_itself_a_link_to_a_neighbouring_folder_is_not_listed_registered_or_read()
{
    let case = case();
    let document_id = case.registered_bitewing();
    neighbour_file(&case, "bitewing.png", BITEWING_BYTES);
    neighbour_file(&case, "secret.png", SECRET_BYTES);
    link_chart_folder_to_neighbour(&case);
    assert_outside_chart_folder(unregistered_files(case.db(), &READER, &case.books.chart_id));
    assert_outside_chart_folder(case.register("secret", &case.chart_path("secret.png")));
    assert_outside_chart_folder(document_file(case.db(), &READER, &document_id));
    assert_outside_chart_folder(verify_document(case.db(), &READER, &document_id));
    assert_eq!(file_audit_rows(&case, "failed"), 1);
    assert_eq!(file_audit_rows(&case, "success"), 0);
}

#[test]
fn unregistered_files_stops_walking_at_the_entry_limit() {
    let case = case();
    for name in ["a", "b", "c", "d", "e"] {
        case.put(&format!("{name}.png"), name.as_bytes());
    }
    let listed = unregistered_files_up_to(case.db(), &READER, &case.books.chart_id, 3).unwrap();
    assert_eq!(listed.len(), 3);
    let all = unregistered_files_up_to(case.db(), &READER, &case.books.chart_id, 5).unwrap();
    assert_eq!(all.len(), 5);
}

#[cfg(unix)]
#[test]
fn unregistered_files_never_opens_a_folder_past_the_entry_limit() {
    use std::os::unix::fs::PermissionsExt;
    let case = case();
    case.put("d1/d2/d3/locked/x.png", b"x");
    let locked = case.share.root.join(case.chart_path("d1/d2/d3/locked"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let opens_anyway = fs::read_dir(&locked).is_ok();
    let listed = unregistered_files_up_to(case.db(), &READER, &case.books.chart_id, 3);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if opens_anyway {
        return;
    }
    assert_eq!(listed.unwrap(), Vec::<String>::new());
}
