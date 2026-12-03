use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use prakari::commands::{CommandError, Reader};
use prakari::db::Db;
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::history::{self, AllergyStatus, MedicalHistory};
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::patients::{self, PeopleHit, PeopleTextQuery};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioSite, ToothRange};
use prakari::perio_comparison;
use prakari::permissions::Permission;
use prakari::staging_evidence;

const BILLING_USER: &str = "01JA0000000000000000000B10";
const UNKNOWN_ID: &str = "01JD00000000000000000099ZZ";
const MALFORMED_ID: &str = "not-an-id";
const NORA_NOTE: &str = "Tooth 19 occlusal amalgam sound on recheck.";
const OWEN_NOTE: &str = "Tooth 3 watch for Owen only.";
const NOTE_WORD: &str = "xylophonebridge";
const FILE_WORD: &str = "quartzfoldername";
const FILE_NAME: &str = "quartzfoldername.txt";
const RADIOGRAPH_BYTES: &[u8] = b"radiograph-bitewing-nora";
const PHOTO_BYTES: &[u8] = b"photo-intraoral-nora";
const OWEN_RADIOGRAPH_BYTES: &[u8] = b"radiograph-bitewing-owen";
const BUCCAL: [PerioSite; 1] = [PerioSite::Buccal];
const PEOPLE_FIELDS: [&str; 8] = [
    "person_id",
    "patient_id",
    "chart_id",
    "display_name",
    "chart_number",
    "birth_date",
    "next_visit",
    "next_visit_withheld",
];
const IDENTITY_FIELDS: [&str; 6] = [
    "person_id",
    "patient_id",
    "chart_id",
    "display_name",
    "chart_number",
    "birth_date",
];

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Share {
        let root = std::env::temp_dir().join(format!(
            "prakari-billing-role-{}-{}",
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
        fs::remove_dir_all(&self.root).unwrap();
    }
}

struct Clinic {
    books: Books,
    share: Share,
}

impl Clinic {
    fn open() -> Clinic {
        let mut books = books();
        let share = Share::new();
        books.db.set_share_root(share.root.clone());
        insert_user_with_template(&books.db, BILLING_USER, "Billing", "bil");
        Clinic { books, share }
    }

    fn db(&self) -> &Db {
        &self.books.db
    }
}

struct Person {
    person_id: String,
    patient_id: String,
    chart_id: String,
}

fn quill(db: &Db, key: &str, first: &str) -> Person {
    let (patient_id, person_id) = new_patient(db, key, first, "Quill");
    let chart_id = office_chart(db, &patient_id);
    Person {
        person_id,
        patient_id,
        chart_id,
    }
}

fn write_note(db: &Db, key: &str, chart_id: &str, body: &str) {
    notes::add_note_revision(
        db,
        &request(key, key),
        &NewRevision::First { chart_id, body },
        &RevisionDetails::default(),
    )
    .unwrap();
}

fn write_exam(db: &Db, key: &str, chart_id: &str, tooth: u8, depth_mm: u8) -> String {
    let entry = PerioEntry {
        teeth: ToothRange {
            first: tooth,
            last: tooth,
        },
        sites: &BUCCAL,
        depth_mm: Some(depth_mm),
        under_threshold: false,
        bleeding: None,
        suppuration: None,
        recession_mm: None,
        fill_empty_only: false,
        mobility: None,
        furcation: None,
        mgj_mm: None,
        mucogingival_defect: None,
        plaque: None,
        calculus: None,
    };
    perio::record_perio_exam(
        db,
        &request(key, key),
        &NewPerioExam {
            chart_id,
            exam_on: service_date(),
            entries: &[entry],
        },
    )
    .unwrap()
}

fn write_file(
    clinic: &Clinic,
    key: &str,
    chart_id: &str,
    file_name: &str,
    bytes: &[u8],
    kind: DocumentKind,
) -> String {
    let relative = format!("{chart_id}/{file_name}");
    clinic.share.write(&relative, bytes);
    documents::register_document(
        clinic.db(),
        &request(key, key),
        &NewDocument {
            chart_id,
            relative_path: &relative,
            kind,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap()
}

type Denial = (String, Option<String>, Option<String>, String);

fn denials(db: &Db, user_id: &str) -> Vec<Denial> {
    db.conn()
        .prepare(
            "SELECT action, permission, patient_id, target_id FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn expect_denial<T: std::fmt::Debug>(
    db: &Db,
    permission: Permission,
    permission_name: &str,
    action: &str,
    patient_id: Option<&str>,
    target_id: &str,
    read: impl FnOnce() -> Result<T, CommandError>,
) -> String {
    assert_eq!(permission.as_str(), permission_name);
    let before = denials(db, BILLING_USER);
    let outcome = read();
    let text = match &outcome {
        Err(error) => format!("{error:?}"),
        Ok(value) => panic!("expected Forbidden {permission:?}, got {value:?}"),
    };
    match outcome {
        Err(CommandError::Forbidden { permission: got }) => assert_eq!(got, permission),
        other => panic!("expected Forbidden {permission:?}, got {other:?}"),
    }
    let after = denials(db, BILLING_USER);
    assert_eq!(&after[..before.len()], before.as_slice());
    assert_eq!(
        &after[before.len()..],
        &[(
            action.to_string(),
            Some(permission_name.to_string()),
            patient_id.map(str::to_string),
            target_id.to_string(),
        )]
    );
    text
}

fn billing() -> Reader<'static> {
    Reader {
        user_id: BILLING_USER,
    }
}

#[test]
fn a_billing_user_is_refused_chart_notes_for_an_existing_unknown_and_malformed_chart_and_one_denied_row_names_the_patient()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    write_note(db, "nora-note", &nora.chart_id, NORA_NOTE);
    write_note(db, "owen-note", &owen.chart_id, OWEN_NOTE);
    let nora_notes = notes::chart_notes(db, &READER, &nora.chart_id).unwrap();
    let owen_notes = notes::chart_notes(db, &READER, &owen.chart_id).unwrap();
    assert_eq!(nora_notes.len(), 1);
    assert_eq!(nora_notes[0].body, NORA_NOTE);
    assert_eq!(owen_notes.len(), 1);
    assert_eq!(owen_notes[0].body, OWEN_NOTE);
    assert_ne!(nora.patient_id, owen.patient_id);

    let nora_text = expect_denial(
        db,
        Permission::NoteView,
        "note.view",
        "chart_notes",
        Some(&nora.patient_id),
        &nora.chart_id,
        || notes::chart_notes(db, &billing(), &nora.chart_id),
    );
    let owen_text = expect_denial(
        db,
        Permission::NoteView,
        "note.view",
        "chart_notes",
        Some(&owen.patient_id),
        &owen.chart_id,
        || notes::chart_notes(db, &billing(), &owen.chart_id),
    );
    let unknown_text = expect_denial(
        db,
        Permission::NoteView,
        "note.view",
        "chart_notes",
        None,
        UNKNOWN_ID,
        || notes::chart_notes(db, &billing(), UNKNOWN_ID),
    );
    let malformed_text = expect_denial(
        db,
        Permission::NoteView,
        "note.view",
        "chart_notes",
        None,
        MALFORMED_ID,
        || notes::chart_notes(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(owen_text, nora_text);
    assert_eq!(unknown_text, nora_text);
    assert_eq!(malformed_text, nora_text);
}

#[test]
fn a_billing_user_is_refused_each_perio_exam_read_for_an_existing_unknown_and_malformed_id_and_one_denied_row_names_the_patient()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    let nora_exam = write_exam(db, "nora-exam", &nora.chart_id, 14, 4);
    let owen_exam = write_exam(db, "owen-exam", &owen.chart_id, 3, 2);
    let nora_current = perio::current_perio_exam(db, &READER, &nora.chart_id)
        .unwrap()
        .expect("nora exam");
    let owen_current = perio::current_perio_exam(db, &READER, &owen.chart_id)
        .unwrap()
        .expect("owen exam");
    assert_eq!(nora_current.exam.id, nora_exam);
    assert_eq!(nora_current.exam.chart_id, nora.chart_id);
    assert_eq!(owen_current.exam.id, owen_exam);
    assert_eq!(owen_current.exam.chart_id, owen.chart_id);
    assert_ne!(nora_exam, owen_exam);
    let nora_listed = perio::list_perio_exams(db, &READER, &nora.chart_id, service_date()).unwrap();
    let owen_listed = perio::list_perio_exams(db, &READER, &owen.chart_id, service_date()).unwrap();
    assert_eq!(
        nora_listed
            .iter()
            .map(|exam| exam.id.as_str())
            .collect::<Vec<_>>(),
        vec![nora_exam.as_str()]
    );
    assert_eq!(
        owen_listed
            .iter()
            .map(|exam| exam.id.as_str())
            .collect::<Vec<_>>(),
        vec![owen_exam.as_str()]
    );
    let nora_replay = perio::replay_perio_exam(db, &READER, &nora_exam)
        .unwrap()
        .expect("nora replay");
    let owen_replay = perio::replay_perio_exam(db, &READER, &owen_exam)
        .unwrap()
        .expect("owen replay");
    assert_eq!(nora_replay.exam.chart_id, nora.chart_id);
    assert_eq!(owen_replay.exam.chart_id, owen.chart_id);
    let nora_compare = perio_comparison::compare_perio_exam(db, &READER, &nora_exam)
        .unwrap()
        .expect("nora comparison");
    let owen_compare = perio_comparison::compare_perio_exam(db, &READER, &owen_exam)
        .unwrap()
        .expect("owen comparison");
    assert_eq!(nora_compare.chart_id, nora.chart_id);
    assert_eq!(nora_compare.exam_id, nora_exam);
    assert_eq!(owen_compare.chart_id, owen.chart_id);
    assert_eq!(owen_compare.exam_id, owen_exam);
    staging_evidence::staging_evidence(db, &READER, &nora.chart_id).unwrap();
    staging_evidence::staging_evidence(db, &READER, &owen.chart_id).unwrap();

    let chart_reads: [(&str, &str, &str); 2] = [
        ("current_perio_exam", &nora.chart_id, &nora.patient_id),
        ("current_perio_exam", &owen.chart_id, &owen.patient_id),
    ];
    let mut current_text = String::new();
    for (action, chart_id, patient_id) in chart_reads {
        let text = expect_denial(
            db,
            Permission::ChartView,
            "chart.view",
            action,
            Some(patient_id),
            chart_id,
            || perio::current_perio_exam(db, &billing(), chart_id),
        );
        if current_text.is_empty() {
            current_text = text;
        } else {
            assert_eq!(text, current_text);
        }
    }
    let unknown_current = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "current_perio_exam",
        None,
        UNKNOWN_ID,
        || perio::current_perio_exam(db, &billing(), UNKNOWN_ID),
    );
    let malformed_current = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "current_perio_exam",
        None,
        MALFORMED_ID,
        || perio::current_perio_exam(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(unknown_current, current_text);
    assert_eq!(malformed_current, current_text);

    let mut list_text = String::new();
    for (chart_id, patient_id) in [
        (&nora.chart_id, &nora.patient_id),
        (&owen.chart_id, &owen.patient_id),
    ] {
        let text = expect_denial(
            db,
            Permission::ChartView,
            "chart.view",
            "list_perio_exams",
            Some(patient_id),
            chart_id,
            || perio::list_perio_exams(db, &billing(), chart_id, service_date()),
        );
        if list_text.is_empty() {
            list_text = text;
        } else {
            assert_eq!(text, list_text);
        }
    }
    let unknown_list = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "list_perio_exams",
        None,
        UNKNOWN_ID,
        || perio::list_perio_exams(db, &billing(), UNKNOWN_ID, service_date()),
    );
    let malformed_list = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "list_perio_exams",
        None,
        MALFORMED_ID,
        || perio::list_perio_exams(db, &billing(), MALFORMED_ID, service_date()),
    );
    assert_eq!(unknown_list, list_text);
    assert_eq!(malformed_list, list_text);

    let mut replay_text = String::new();
    for (exam_id, patient_id) in [
        (&nora_exam, &nora.patient_id),
        (&owen_exam, &owen.patient_id),
    ] {
        let text = expect_denial(
            db,
            Permission::ChartView,
            "chart.view",
            "replay_perio_exam",
            Some(patient_id),
            exam_id,
            || perio::replay_perio_exam(db, &billing(), exam_id),
        );
        if replay_text.is_empty() {
            replay_text = text;
        } else {
            assert_eq!(text, replay_text);
        }
    }
    let unknown_replay = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "replay_perio_exam",
        None,
        UNKNOWN_ID,
        || perio::replay_perio_exam(db, &billing(), UNKNOWN_ID),
    );
    let malformed_replay = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "replay_perio_exam",
        None,
        MALFORMED_ID,
        || perio::replay_perio_exam(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(unknown_replay, replay_text);
    assert_eq!(malformed_replay, replay_text);

    let mut compare_text = String::new();
    for (exam_id, patient_id) in [
        (&nora_exam, &nora.patient_id),
        (&owen_exam, &owen.patient_id),
    ] {
        let text = expect_denial(
            db,
            Permission::ChartView,
            "chart.view",
            "compare_perio_exam",
            Some(patient_id),
            exam_id,
            || perio_comparison::compare_perio_exam(db, &billing(), exam_id),
        );
        if compare_text.is_empty() {
            compare_text = text;
        } else {
            assert_eq!(text, compare_text);
        }
    }
    let unknown_compare = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "compare_perio_exam",
        None,
        UNKNOWN_ID,
        || perio_comparison::compare_perio_exam(db, &billing(), UNKNOWN_ID),
    );
    let malformed_compare = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "compare_perio_exam",
        None,
        MALFORMED_ID,
        || perio_comparison::compare_perio_exam(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(unknown_compare, compare_text);
    assert_eq!(malformed_compare, compare_text);

    let mut staging_text = String::new();
    for (chart_id, patient_id) in [
        (&nora.chart_id, &nora.patient_id),
        (&owen.chart_id, &owen.patient_id),
    ] {
        let text = expect_denial(
            db,
            Permission::ChartView,
            "chart.view",
            "staging_evidence",
            Some(patient_id),
            chart_id,
            || staging_evidence::staging_evidence(db, &billing(), chart_id),
        );
        if staging_text.is_empty() {
            staging_text = text;
        } else {
            assert_eq!(text, staging_text);
        }
    }
    let unknown_staging = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "staging_evidence",
        None,
        UNKNOWN_ID,
        || staging_evidence::staging_evidence(db, &billing(), UNKNOWN_ID),
    );
    let malformed_staging = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "staging_evidence",
        None,
        MALFORMED_ID,
        || staging_evidence::staging_evidence(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(unknown_staging, staging_text);
    assert_eq!(malformed_staging, staging_text);
    assert_eq!(current_text, list_text);
    assert_eq!(current_text, replay_text);
    assert_eq!(current_text, compare_text);
    assert_eq!(current_text, staging_text);
}

#[test]
fn a_billing_user_is_refused_chart_documents_and_radiograph_and_image_files_and_one_denied_row_names_the_patient()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    let radiograph_id = write_file(
        &clinic,
        "nora-radio",
        &nora.chart_id,
        "bitewing.txt",
        RADIOGRAPH_BYTES,
        DocumentKind::Radiograph,
    );
    let photo_id = write_file(
        &clinic,
        "nora-photo",
        &nora.chart_id,
        "intraoral.txt",
        PHOTO_BYTES,
        DocumentKind::Photo,
    );
    let owen_radiograph_id = write_file(
        &clinic,
        "owen-radio",
        &owen.chart_id,
        "bitewing.txt",
        OWEN_RADIOGRAPH_BYTES,
        DocumentKind::Radiograph,
    );
    let nora_listed = documents::chart_documents(db, &READER, &nora.chart_id).unwrap();
    let owen_listed = documents::chart_documents(db, &READER, &owen.chart_id).unwrap();
    assert_eq!(
        pairs(&nora_listed),
        vec![
            (photo_id.as_str(), "photo"),
            (radiograph_id.as_str(), "radiograph"),
        ]
    );
    assert_eq!(
        pairs(&owen_listed),
        vec![(owen_radiograph_id.as_str(), "radiograph")]
    );
    let radiograph = documents::document_file(db, &READER, &radiograph_id).unwrap();
    let photo = documents::document_file(db, &READER, &photo_id).unwrap();
    let owen_radiograph = documents::document_file(db, &READER, &owen_radiograph_id).unwrap();
    assert_eq!(radiograph.bytes, RADIOGRAPH_BYTES);
    assert_eq!(photo.bytes, PHOTO_BYTES);
    assert_eq!(owen_radiograph.bytes, OWEN_RADIOGRAPH_BYTES);
    assert_ne!(radiograph.bytes, photo.bytes);
    assert_ne!(radiograph.bytes, owen_radiograph.bytes);

    let nora_list_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "chart_documents",
        Some(&nora.patient_id),
        &nora.chart_id,
        || documents::chart_documents(db, &billing(), &nora.chart_id),
    );
    let owen_list_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "chart_documents",
        Some(&owen.patient_id),
        &owen.chart_id,
        || documents::chart_documents(db, &billing(), &owen.chart_id),
    );
    let unknown_list = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "chart_documents",
        None,
        UNKNOWN_ID,
        || documents::chart_documents(db, &billing(), UNKNOWN_ID),
    );
    let malformed_list = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "chart_documents",
        None,
        MALFORMED_ID,
        || documents::chart_documents(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(owen_list_text, nora_list_text);
    assert_eq!(unknown_list, nora_list_text);
    assert_eq!(malformed_list, nora_list_text);

    let radiograph_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "document_file",
        Some(&nora.patient_id),
        &radiograph_id,
        || documents::document_file(db, &billing(), &radiograph_id),
    );
    let photo_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "document_file",
        Some(&nora.patient_id),
        &photo_id,
        || documents::document_file(db, &billing(), &photo_id),
    );
    let owen_file_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "document_file",
        Some(&owen.patient_id),
        &owen_radiograph_id,
        || documents::document_file(db, &billing(), &owen_radiograph_id),
    );
    let unknown_file = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "document_file",
        None,
        UNKNOWN_ID,
        || documents::document_file(db, &billing(), UNKNOWN_ID),
    );
    let malformed_file = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "document_file",
        None,
        MALFORMED_ID,
        || documents::document_file(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(photo_text, radiograph_text);
    assert_eq!(owen_file_text, radiograph_text);
    assert_eq!(unknown_file, radiograph_text);
    assert_eq!(malformed_file, radiograph_text);
    assert_eq!(radiograph_text, nora_list_text);

    let nora_loose = format!("{}/nora-unregistered-scan.txt", nora.chart_id);
    let owen_loose = format!("{}/owen-unregistered-scan.txt", owen.chart_id);
    clinic.share.write(&nora_loose, b"nora-unregistered-bytes");
    clinic.share.write(&owen_loose, b"owen-unregistered-bytes");
    assert_eq!(
        documents::unregistered_files(db, &READER, &nora.chart_id).unwrap(),
        vec![nora_loose.clone()]
    );
    assert_eq!(
        documents::unregistered_files(db, &READER, &owen.chart_id).unwrap(),
        vec![owen_loose.clone()]
    );
    let nora_loose_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "unregistered_files",
        Some(&nora.patient_id),
        &nora.chart_id,
        || documents::unregistered_files(db, &billing(), &nora.chart_id),
    );
    let owen_loose_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "unregistered_files",
        Some(&owen.patient_id),
        &owen.chart_id,
        || documents::unregistered_files(db, &billing(), &owen.chart_id),
    );
    let unknown_loose = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "unregistered_files",
        None,
        UNKNOWN_ID,
        || documents::unregistered_files(db, &billing(), UNKNOWN_ID),
    );
    let malformed_loose = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "unregistered_files",
        None,
        MALFORMED_ID,
        || documents::unregistered_files(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(owen_loose_text, nora_loose_text);
    assert_eq!(unknown_loose, nora_loose_text);
    assert_eq!(malformed_loose, nora_loose_text);
    assert_eq!(nora_loose_text, nora_list_text);
}

#[test]
fn a_billing_user_is_refused_medical_history_for_an_existing_unknown_and_malformed_chart_and_one_denied_row_names_the_patient()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    let empty = MedicalHistory {
        allergy_status: AllergyStatus::UnknownHistory,
        last_review: None,
        allergies: Vec::new(),
        medications: Vec::new(),
        risk_flags: Vec::new(),
        vitals: Vec::new(),
        premed_taken_today: None,
        acknowledgments: Vec::new(),
    };
    assert_eq!(
        history::medical_history(db, &READER, &nora.chart_id).unwrap(),
        empty
    );
    assert_eq!(
        history::medical_history(db, &READER, &owen.chart_id).unwrap(),
        empty
    );
    assert_ne!(nora.patient_id, owen.patient_id);
    assert_ne!(nora.chart_id, owen.chart_id);

    let nora_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "medical_history",
        Some(&nora.patient_id),
        &nora.chart_id,
        || history::medical_history(db, &billing(), &nora.chart_id),
    );
    let owen_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "medical_history",
        Some(&owen.patient_id),
        &owen.chart_id,
        || history::medical_history(db, &billing(), &owen.chart_id),
    );
    let unknown_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "medical_history",
        None,
        UNKNOWN_ID,
        || history::medical_history(db, &billing(), UNKNOWN_ID),
    );
    let malformed_text = expect_denial(
        db,
        Permission::ChartView,
        "chart.view",
        "medical_history",
        None,
        MALFORMED_ID,
        || history::medical_history(db, &billing(), MALFORMED_ID),
    );
    assert_eq!(owen_text, nora_text);
    assert_eq!(unknown_text, nora_text);
    assert_eq!(malformed_text, nora_text);
}

fn pairs(listed: &[documents::ListedDocument]) -> Vec<(&str, &str)> {
    listed
        .iter()
        .map(|document| (document.id.as_str(), document.kind.as_str()))
        .collect()
}

#[test]
fn a_billing_search_returns_the_same_non_identity_fields_for_a_patient_with_notes_perio_and_documents_and_one_without()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    write_note(db, "nora-note", &nora.chart_id, NORA_NOTE);
    let nora_exam = write_exam(db, "nora-exam", &nora.chart_id, 14, 4);
    let radiograph_id = write_file(
        &clinic,
        "nora-radio",
        &nora.chart_id,
        "bitewing.txt",
        RADIOGRAPH_BYTES,
        DocumentKind::Radiograph,
    );
    let photo_id = write_file(
        &clinic,
        "nora-photo",
        &nora.chart_id,
        "intraoral.txt",
        PHOTO_BYTES,
        DocumentKind::Photo,
    );
    assert_eq!(
        notes::chart_notes(db, &READER, &nora.chart_id).unwrap()[0].body,
        NORA_NOTE
    );
    assert!(
        notes::chart_notes(db, &READER, &owen.chart_id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        perio::current_perio_exam(db, &READER, &nora.chart_id)
            .unwrap()
            .expect("nora exam")
            .exam
            .id,
        nora_exam
    );
    assert!(
        perio::current_perio_exam(db, &READER, &owen.chart_id)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        documents::document_file(db, &READER, &radiograph_id)
            .unwrap()
            .bytes,
        RADIOGRAPH_BYTES
    );
    assert_eq!(
        documents::document_file(db, &READER, &photo_id)
            .unwrap()
            .bytes,
        PHOTO_BYTES
    );
    assert!(
        documents::chart_documents(db, &READER, &owen.chart_id)
            .unwrap()
            .is_empty()
    );

    let hits = patients::search_matching_people(
        db,
        &billing(),
        &PeopleTextQuery {
            text: "quill",
            limit: 20,
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 2);
    let nora_hit = named(&hits, "Nora Quill");
    let owen_hit = named(&hits, "Owen Quill");
    assert_eq!(nora_hit.person_id, nora.person_id);
    assert_eq!(owen_hit.person_id, owen.person_id);
    assert_eq!(nora_hit.patient_id, nora.patient_id);
    assert_eq!(owen_hit.patient_id, owen.patient_id);
    assert_eq!(nora_hit.chart_id.as_deref(), Some(nora.chart_id.as_str()));
    assert_eq!(owen_hit.chart_id.as_deref(), Some(owen.chart_id.as_str()));
    assert_eq!(nora_hit.display_name, "Nora Quill");
    assert_eq!(owen_hit.display_name, "Owen Quill");
    assert_eq!(nora_hit.chart_number, None);
    assert_eq!(owen_hit.chart_number, None);
    assert_eq!(nora_hit.birth_date, None);
    assert_eq!(owen_hit.birth_date, None);
    assert_eq!(nora_hit.next_visit, None);
    assert_eq!(owen_hit.next_visit, None);
    assert!(!nora_hit.next_visit_withheld);
    assert!(!owen_hit.next_visit_withheld);
    let nora_fields = debug_fields(nora_hit);
    let owen_fields = debug_fields(owen_hit);
    assert_eq!(
        nora_fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        PEOPLE_FIELDS
    );
    assert_eq!(
        owen_fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        PEOPLE_FIELDS
    );
    for ((nora_name, nora_value), (owen_name, owen_value)) in
        nora_fields.iter().zip(owen_fields.iter())
    {
        assert_eq!(nora_name, owen_name);
        if !IDENTITY_FIELDS.contains(&nora_name.as_str()) {
            assert_eq!(nora_value, owen_value);
        }
    }
    for hit in [&nora_hit, &owen_hit] {
        let rendered = format!("{hit:?}");
        assert!(!rendered.contains(NORA_NOTE), "{rendered}");
        assert!(!rendered.contains("radiograph-bitewing-nora"), "{rendered}");
        assert!(!rendered.contains("photo-intraoral-nora"), "{rendered}");
    }
}

#[test]
fn a_billing_search_for_a_note_body_or_a_document_file_name_returns_no_row_and_the_patient_name_still_returns_the_row()
 {
    let clinic = Clinic::open();
    let db = clinic.db();
    let nora = quill(db, "nora", "Nora");
    let owen = quill(db, "owen", "Owen");
    write_note(db, "nora-note", &nora.chart_id, NOTE_WORD);
    let document_id = write_file(
        &clinic,
        "nora-file",
        &nora.chart_id,
        FILE_NAME,
        b"stored-scan",
        DocumentKind::Radiograph,
    );
    assert_eq!(
        notes::chart_notes(db, &READER, &nora.chart_id).unwrap()[0].body,
        NOTE_WORD
    );
    assert!(
        notes::chart_notes(db, &READER, &owen.chart_id)
            .unwrap()
            .is_empty()
    );
    let stored = documents::document_file(db, &READER, &document_id).unwrap();
    assert_eq!(stored.file_name, FILE_NAME);
    assert_eq!(stored.bytes, b"stored-scan");
    assert!(
        documents::chart_documents(db, &READER, &owen.chart_id)
            .unwrap()
            .is_empty()
    );
    for name in ["Nora Quill", "Owen Quill"] {
        assert!(!name.to_lowercase().contains(NOTE_WORD), "{name}");
        assert!(!name.to_lowercase().contains(FILE_WORD), "{name}");
    }

    assert_eq!(billing_hits(db, NOTE_WORD), Vec::new());
    assert_eq!(billing_hits(db, FILE_WORD), Vec::new());
    assert_eq!(
        billing_hits(db, "Nora"),
        vec![person_hit(&nora, "Nora Quill")]
    );
    assert_eq!(
        billing_hits(db, "Owen"),
        vec![person_hit(&owen, "Owen Quill")]
    );
}

fn billing_hits(db: &Db, text: &str) -> Vec<PeopleHit> {
    patients::search_matching_people(db, &billing(), &PeopleTextQuery { text, limit: 20 }).unwrap()
}

fn person_hit(person: &Person, name: &str) -> PeopleHit {
    PeopleHit {
        person_id: person.person_id.clone(),
        patient_id: person.patient_id.clone(),
        chart_id: Some(person.chart_id.clone()),
        display_name: name.to_string(),
        chart_number: None,
        birth_date: None,
        next_visit: None,
        next_visit_withheld: false,
    }
}

fn named<'a>(hits: &'a [PeopleHit], name: &str) -> &'a PeopleHit {
    hits.iter()
        .find(|hit| hit.display_name == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn debug_fields(value: &impl std::fmt::Debug) -> Vec<(String, String)> {
    let text = format!("{value:?}");
    let start = text.find('{').expect("debug struct");
    let body = text[start + 1..].trim_end();
    let body = body.strip_suffix('}').expect("debug struct end").trim();
    split_top_level(body)
        .into_iter()
        .map(|piece| {
            let (name, raw) = piece.split_once(':').expect("field");
            (name.trim().to_string(), raw.trim().to_string())
        })
        .collect()
}

fn split_top_level(body: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (index, character) in body.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(body[start..index].to_string());
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(body[start..].to_string());
    parts
}
