use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDate;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::coverage::{self, NewEstimate};
use prakari::day_book::{self, UpcomingCoverage};
use prakari::db::Db;
use prakari::documents::{self, DocumentError, DocumentKind, NewDocument};
use prakari::local_time::LocalRange;
use prakari::patients::NewPerson;
use prakari::permissions::Permission;
use prakari::registration::{
    self, CoverageCardSide, CoverageOrdinal, NewCoverage, NewCoverageCard, NewRegistration,
    Registered, Registrant, RegistrationError, SubscriberRelationship,
};
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use prakari::verifications::{self, NewVerification, VerificationOutcome, VerificationSource};
use rusqlite::params;

use crate::common::*;

const DELTA: &str = "01JA0000000000000000000701";
const GUARDIAN: &str = "01JA0000000000000000000702";
const AETNA: &str = "01JA0000000000000000000703";
const DELTA_PPO: &str = "01JA0000000000000000000711";
const GUARDIAN_PPO: &str = "01JA0000000000000000000712";
const AETNA_PPO: &str = "01JA0000000000000000000713";
const FEE_SCHEDULE_BASE: &str = "01JA0000000000000000000720";
const CROWN_CODE: &str = "01JA0000000000000000000721";
const COORDINATOR_USER: &str = "01JA0000000000000000000731";
const VIEW_ONLY_USER: &str = "01JA0000000000000000000732";
const NO_PERM_USER: &str = "01JA0000000000000000000733";
const SCHEDULE_ONLY_USER: &str = "01JA0000000000000000000734";
const UNKNOWN_ID: &str = "01JA0000000000000000009999";

const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];
const JPEG_BYTES: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xFF, 0xD9,
];
const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
const WEBP_BYTES: &[u8] = &[
    b'R', b'I', b'F', b'F', 0x14, 0x00, 0x00, 0x00, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b' ',
    0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const HTML_BYTES: &[u8] = b"<!doctype html><html><body>not a card</body></html>";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct ShareDir {
    root: PathBuf,
}

impl ShareDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-card-scan-{}-{}",
            std::process::id(),
            NEXT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        ShareDir { root }
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for ShareDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Desk {
    db: Db,
    share: ShareDir,
    patient: Registered,
    other_patient: Registered,
}

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn coordinator_request<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: COORDINATOR_USER,
        idempotency_key: key,
        request_hash: key,
    }
}

fn grant_user(db: &Db, user_id: &str, role_id: &str, name: &str, permissions: &[Permission]) {
    insert_user(db, user_id, name);
    create_role(db, role_id, name, permissions);
    assign_role(db, user_id, role_id, None);
}

fn setup() -> Desk {
    let mut db = prakari_db();
    let share = ShareDir::new();
    db.set_share_root(share.root.clone());
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(&db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    for weekday in 1..=5 {
        for (provider_id, operatory_id) in [
            (Some(PRAKARI_PROVIDER), None),
            (None, Some(PRAKARI_OPERATORY)),
        ] {
            insert_prakari_availability_rule(
                &db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "08:00",
                    end_time: "17:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    grant_user(
        &db,
        COORDINATOR_USER,
        "01JA0000000000000000000741",
        "Coordinator",
        &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
            Permission::ScheduleBook,
        ],
    );
    grant_user(
        &db,
        VIEW_ONLY_USER,
        "01JA0000000000000000000742",
        "Viewer",
        &[Permission::PatientView],
    );
    grant_user(
        &db,
        SCHEDULE_ONLY_USER,
        "01JA0000000000000000000743",
        "Scheduler",
        &[Permission::ScheduleView],
    );
    grant_user(
        &db,
        NO_PERM_USER,
        "01JA0000000000000000000744",
        "NoPerm",
        &[],
    );
    execute(
        &db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
        [FEE_SCHEDULE_BASE, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        [FEE_SCHEDULE_BASE, PRAKARI_PRACTICE],
    );
    insert_code(&db, CROWN_CODE, "D2740");
    insert_fee(&db, FEE_SCHEDULE_BASE, CROWN_CODE, Some(100_000));
    for (id, name) in [(DELTA, "Delta"), (GUARDIAN, "Guardian"), (AETNA, "Aetna")] {
        execute(
            &db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    for (plan_id, carrier_id, name, coinsurance) in [
        (DELTA_PPO, DELTA, "Delta PPO", 50_i64),
        (GUARDIAN_PPO, GUARDIAN, "Guardian PPO", 80_i64),
        (AETNA_PPO, AETNA, "Aetna PPO", 70_i64),
    ] {
        db.conn()
            .execute(
                "INSERT INTO insurance_plan \
                 (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
                  coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
                 VALUES (?1, ?2, ?3, ?4, 'amount', 0, 'percent', ?5, 'unlimited', NULL)",
                params![plan_id, PRAKARI_PRACTICE, carrier_id, name, coinsurance],
            )
            .unwrap();
    }
    let patient = register(&db, "maya", "Maya", "Chen");
    let other_patient = register(&db, "omar", "Omar", "Patel");
    Desk {
        db,
        share,
        patient,
        other_patient,
    }
}

fn register(db: &Db, key: &str, first: &str, last: &str) -> Registered {
    registration::register_patient(
        db,
        &coordinator_request(key),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: first,
                last_name: last,
                birth_date: Some(date("1990-05-15")),
                mobile_phone: None,
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap()
}

fn chart_folder(db: &Db, chart_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT document_folder FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn own_primary<'a>(patient: &'a Registered, plan_id: &'a str, from: &'a str) -> NewCoverage<'a> {
    NewCoverage {
        patient_id: &patient.patient_id,
        insurance_plan_id: plan_id,
        subscriber_person_id: &patient.person_id,
        subscriber_relationship: SubscriberRelationship::SelfSubscriber,
        member_id: Some("MEM-100"),
        group_number: Some("GRP-100"),
        ordinal: CoverageOrdinal::Primary,
        effective_from: date(from),
        demote_existing_primary: false,
    }
}

fn book_on(db: &Db, patient_id: &str, day: &str, hour: &str, key: &str) -> String {
    let starts = format!("{day}T{hour}:00:00");
    let ends = format!("{day}T{hour}:40:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &coordinator_request(key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: PRAKARI_OPERATORY,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn coverage_document_schema_enforces_checks_triggers_immutability_and_fk_indexes() {
    let desk = setup();
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let other_folder = chart_folder(&desk.db, &desk.other_patient.chart_id);
    desk.share.write(&format!("{folder}/card.png"), PNG_BYTES);
    desk.share.write(&format!("{folder}/scan.png"), PNG_BYTES);
    desk.share.write(&format!("{folder}/photo.png"), PNG_BYTES);
    desk.share.write(&format!("{folder}/xray.png"), PNG_BYTES);
    desk.share.write(&format!("{folder}/form.pdf"), PDF_BYTES);
    desk.share
        .write(&format!("{other_folder}/other.png"), PNG_BYTES);

    let coverage_id = registration::add_coverage(
        &desk.db,
        &coordinator_request("cov-1"),
        &own_primary(&desk.patient, DELTA_PPO, "2026-01-01"),
    )
    .unwrap();

    let register_doc = |key: &str, chart_id: &str, path: &str, kind: DocumentKind| -> String {
        documents::register_document(
            &desk.db,
            &CommandRequest {
                user_id: PRAKARI_ACTOR,
                idempotency_key: key,
                request_hash: key,
            },
            &NewDocument {
                chart_id,
                relative_path: path,
                kind,
                teeth: &[],
                procedure_id: None,
                provider_id: None,
                acquired_on: None,
            },
        )
        .unwrap()
    };

    let card_doc = register_doc(
        "doc-card",
        &desk.patient.chart_id,
        &format!("{folder}/card.png"),
        DocumentKind::InsuranceCard,
    );
    let scan_doc = register_doc(
        "doc-scan",
        &desk.patient.chart_id,
        &format!("{folder}/scan.png"),
        DocumentKind::Scan,
    );
    let photo_doc = register_doc(
        "doc-photo",
        &desk.patient.chart_id,
        &format!("{folder}/photo.png"),
        DocumentKind::Photo,
    );
    let xray_doc = register_doc(
        "doc-xray",
        &desk.patient.chart_id,
        &format!("{folder}/xray.png"),
        DocumentKind::Radiograph,
    );
    let form_doc = register_doc(
        "doc-form",
        &desk.patient.chart_id,
        &format!("{folder}/form.pdf"),
        DocumentKind::Form,
    );
    let other_doc = register_doc(
        "doc-other",
        &desk.other_patient.chart_id,
        &format!("{other_folder}/other.png"),
        DocumentKind::InsuranceCard,
    );

    let command_id: String = desk
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    for (id, doc, side) in [
        ("cd-1", &card_doc, "front"),
        ("cd-2", &scan_doc, "back"),
        ("cd-3", &photo_doc, "both"),
    ] {
        desk.db
            .conn()
            .execute(
                "INSERT INTO coverage_document (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, '2026-11-03T16:00:00.000Z', ?6, ?7)",
                params![id, coverage_id, desk.patient.chart_id, doc, side, COORDINATOR_USER, command_id],
            )
            .unwrap();
    }

    assert!(
        desk.db
            .conn()
            .execute(
                "INSERT INTO coverage_document (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
                 VALUES ('cd-dup', ?1, ?2, ?3, 'front', '2026-11-03T16:00:00.000Z', ?4, ?5)",
                params![coverage_id, desk.patient.chart_id, card_doc, COORDINATOR_USER, command_id],
            )
            .is_err()
    );
    assert!(
        desk.db
            .conn()
            .execute(
                "INSERT INTO coverage_document (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
                 VALUES ('cd-bad-side', ?1, ?2, ?3, 'inside', '2026-11-03T16:00:00.000Z', ?4, ?5)",
                params![coverage_id, desk.patient.chart_id, card_doc, COORDINATOR_USER, command_id],
            )
            .is_err()
    );
    assert!(
        desk.db
            .conn()
            .execute(
                "INSERT INTO coverage_document (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
                 VALUES ('cd-blank-at', ?1, ?2, ?3, 'front', '', ?4, ?5)",
                params![coverage_id, desk.patient.chart_id, card_doc, COORDINATOR_USER, command_id],
            )
            .is_err()
    );
    for (id, bad_doc) in [
        ("cd-xray", &xray_doc),
        ("cd-form", &form_doc),
        ("cd-other-chart", &other_doc),
    ] {
        let error = desk
            .db
            .conn()
            .execute(
                "INSERT INTO coverage_document (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
                 VALUES (?1, ?2, ?3, ?4, 'front', '2026-11-03T16:00:00.000Z', ?5, ?6)",
                params![id, coverage_id, desk.patient.chart_id, bad_doc, COORDINATOR_USER, command_id],
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(
                "coverage document must be an insurance card, scan or photo on the same chart"
            ),
            "{id}: {error}"
        );
    }

    let update_err = desk
        .db
        .conn()
        .execute(
            "UPDATE coverage_document SET side = 'back' WHERE id = 'cd-1'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(
        update_err.contains("coverage document is immutable"),
        "{update_err}"
    );

    let delete_err = desk
        .db
        .conn()
        .execute("DELETE FROM coverage_document WHERE id = 'cd-1'", [])
        .unwrap_err()
        .to_string();
    assert!(
        delete_err.contains("coverage document is immutable"),
        "{delete_err}"
    );

    let columns = |index_name: &str| -> Vec<String> {
        let mut statement = desk
            .db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        statement
            .query_map([index_name], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(columns("coverage_document_chart"), vec!["chart_id"]);
    assert_eq!(columns("coverage_document_coverage"), vec!["coverage_id"]);
    assert_eq!(columns("coverage_document_document"), vec!["document_id"]);
    assert_eq!(columns("coverage_document_scanned_by"), vec!["scanned_by"]);
    assert_eq!(columns("coverage_document_command"), vec!["command_id"]);
}

#[test]
fn scanning_a_new_card_at_check_in_preserves_prior_coverage_and_verifications_and_allows_verifying_new_plan()
 {
    let desk = setup();
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let card_path = format!("{folder}/guardian-front.png");
    desk.share.write(&card_path, PNG_BYTES);

    let prior_id = registration::add_coverage(
        &desk.db,
        &coordinator_request("prior-cov"),
        &NewCoverage {
            member_id: Some("DLT-100"),
            group_number: Some("DLT-G"),
            ..own_primary(&desk.patient, DELTA_PPO, "2026-01-01")
        },
    )
    .unwrap();
    let prior_ver_id = verifications::record_verification(
        &desk.db,
        &coordinator_request("prior-ver"),
        &NewVerification {
            patient_id: &desk.patient.patient_id,
            coverage_id: &prior_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-05-01"),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: Some("DELTA-PRIOR-1"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();

    let coordinator = Reader {
        user_id: COORDINATOR_USER,
    };
    assert_eq!(
        registration::unfiled_card_files(&desk.db, &coordinator, &desk.patient.patient_id).unwrap(),
        vec![card_path.clone()]
    );

    let card_input = NewCoverageCard {
        coverage: NewCoverage {
            member_id: Some("GRD-900"),
            group_number: Some("GRD-G"),
            ..own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01")
        },
        relative_path: &card_path,
        side: CoverageCardSide::Front,
    };
    let scanned =
        registration::scan_insurance_card(&desk.db, &coordinator_request("scan-1"), &card_input)
            .unwrap();
    let replayed =
        registration::scan_insurance_card(&desk.db, &coordinator_request("scan-1"), &card_input)
            .unwrap();
    assert_eq!(replayed, scanned);
    assert_ne!(scanned.coverage_id, prior_id);

    assert!(
        registration::unfiled_card_files(&desk.db, &coordinator, &desk.patient.patient_id)
            .unwrap()
            .is_empty()
    );

    let doc_kind: String = desk
        .db
        .conn()
        .query_row(
            "SELECT kind FROM document WHERE id = ?1",
            [&scanned.document_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(doc_kind, "insurance_card");

    let new_ver_id = verifications::record_verification(
        &desk.db,
        &coordinator_request("new-ver"),
        &NewVerification {
            patient_id: &desk.patient.patient_id,
            coverage_id: &scanned.coverage_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-11-03"),
            terminated_on: None,
            source: VerificationSource::Portal,
            reference: Some("GRD-NEW-2"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();

    let view = registration::registration_view(&desk.db, &coordinator, &desk.patient.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(view.coverage.len(), 2);

    let prior = &view.coverage[0];
    assert_eq!(prior.coverage_id, prior_id);
    assert_eq!(prior.plan_name, "Delta PPO");
    assert_eq!(prior.effective_from, date("2026-01-01"));
    assert_eq!(prior.effective_to, Some(date("2026-11-01")));
    assert_eq!(prior.member_id.as_deref(), Some("DLT-100"));
    assert_eq!(prior.verifications.len(), 1);
    assert_eq!(prior.verifications[0].verification_id, prior_ver_id);
    assert_eq!(
        prior.verifications[0].reference.as_deref(),
        Some("DELTA-PRIOR-1")
    );
    assert!(prior.card_documents.is_empty());

    let current = &view.coverage[1];
    assert_eq!(current.coverage_id, scanned.coverage_id);
    assert_eq!(current.plan_name, "Guardian PPO");
    assert_eq!(current.effective_from, date("2026-11-01"));
    assert_eq!(current.effective_to, None);
    assert_eq!(current.member_id.as_deref(), Some("GRD-900"));
    assert_eq!(current.verifications.len(), 1);
    assert_eq!(current.verifications[0].verification_id, new_ver_id);
    assert_eq!(
        current.verifications[0].reference.as_deref(),
        Some("GRD-NEW-2")
    );
    assert_eq!(current.card_documents.len(), 1);
    assert_eq!(current.card_documents[0].document_id, scanned.document_id);
    assert_eq!(current.card_documents[0].side, CoverageCardSide::Front);
    assert_eq!(current.card_documents[0].file_name, "guardian-front.png");
    assert_eq!(current.card_documents[0].media_type, "image/png");

    let view_only = Reader {
        user_id: VIEW_ONLY_USER,
    };
    let downloaded = registration::coverage_card_file(
        &desk.db,
        &view_only,
        &desk.patient.patient_id,
        &scanned.coverage_id,
        &scanned.document_id,
    )
    .unwrap();
    assert_eq!(downloaded.bytes, PNG_BYTES);
    assert_eq!(downloaded.media_type, "image/png");
    assert_eq!(downloaded.file_name, "guardian-front.png");

    let audit_count: i64 = desk
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'scan_insurance_card' AND target_table = 'coverage_document' \
               AND target_id = ?1 AND outcome = 'success'",
            [&scanned.coverage_document_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);
}

#[test]
fn effective_date_determines_which_plan_applies_to_todays_service_date_and_estimates_and_day_book()
{
    let desk = setup();
    let coordinator = Reader {
        user_id: COORDINATOR_USER,
    };
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let guardian_path = format!("{folder}/guardian.pdf");
    desk.share.write(&guardian_path, PDF_BYTES);

    let delta_id = registration::add_coverage(
        &desk.db,
        &coordinator_request("delta-cov"),
        &own_primary(&desk.patient, DELTA_PPO, "2026-01-01"),
    )
    .unwrap();
    verifications::record_verification(
        &desk.db,
        &coordinator_request("delta-ver"),
        &NewVerification {
            patient_id: &desk.patient.patient_id,
            coverage_id: &delta_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-05-01"),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: Some("DELTA-OK"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();
    let visit_today = book_on(
        &desk.db,
        &desk.patient.patient_id,
        "2026-11-03",
        "09",
        "book-today",
    );

    let guardian = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("scan-guardian"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &guardian_path,
            side: CoverageCardSide::Both,
        },
    )
    .unwrap();

    let today_estimate = coverage::store_estimate(
        &desk.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "est-today",
            request_hash: "est-today",
        },
        &NewEstimate {
            chart_id: &desk.patient.chart_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-11-03"),
        },
    )
    .unwrap();
    assert_eq!(today_estimate.insurer_cents, Some(80_000));
    assert_eq!(today_estimate.patient_cents, Some(20_000));

    let oct_estimate = coverage::store_estimate(
        &desk.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "est-oct",
            request_hash: "est-oct",
        },
        &NewEstimate {
            chart_id: &desk.patient.chart_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-10-15"),
        },
    )
    .unwrap();
    assert_eq!(oct_estimate.insurer_cents, Some(50_000));
    assert_eq!(oct_estimate.patient_cents, Some(50_000));

    let day_before_verify =
        day_book::day_book(&desk.db, &coordinator, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let card_before = day_before_verify
        .appointments
        .iter()
        .find(|entry| entry.appointment_id == visit_today)
        .unwrap();
    assert_eq!(card_before.plan_name.as_deref(), Some("Guardian PPO"));
    assert!(card_before.verify_coverage);
    assert_eq!(card_before.upcoming_coverage, None);

    verifications::record_verification(
        &desk.db,
        &coordinator_request("verify-guardian"),
        &NewVerification {
            patient_id: &desk.patient.patient_id,
            coverage_id: &guardian.coverage_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-11-03"),
            terminated_on: None,
            source: VerificationSource::Portal,
            reference: Some("GRD-VER"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();
    let day_after_verify =
        day_book::day_book(&desk.db, &coordinator, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let card_after = day_after_verify
        .appointments
        .iter()
        .find(|entry| entry.appointment_id == visit_today)
        .unwrap();
    assert_eq!(card_after.plan_name.as_deref(), Some("Guardian PPO"));
    assert!(!card_after.verify_coverage);

    let other_folder = chart_folder(&desk.db, &desk.other_patient.chart_id);
    let aetna_path = format!("{other_folder}/aetna-future.jpg");
    desk.share.write(&aetna_path, JPEG_BYTES);
    let other_delta = registration::add_coverage(
        &desk.db,
        &coordinator_request("other-delta"),
        &own_primary(&desk.other_patient, DELTA_PPO, "2026-01-01"),
    )
    .unwrap();
    verifications::record_verification(
        &desk.db,
        &coordinator_request("other-delta-ver"),
        &NewVerification {
            patient_id: &desk.other_patient.patient_id,
            coverage_id: &other_delta,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-05-01"),
            terminated_on: None,
            source: VerificationSource::Phone,
            reference: Some("OTHER-DELTA"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();
    let other_visit_today = book_on(
        &desk.db,
        &desk.other_patient.patient_id,
        "2026-11-03",
        "11",
        "book-other-today",
    );
    let other_visit_dec = book_on(
        &desk.db,
        &desk.other_patient.patient_id,
        "2026-12-01",
        "10",
        "book-other-dec",
    );

    let future_aetna = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("scan-future-aetna"),
        &NewCoverageCard {
            coverage: own_primary(&desk.other_patient, AETNA_PPO, "2026-12-01"),
            relative_path: &aetna_path,
            side: CoverageCardSide::Front,
        },
    )
    .unwrap();

    verifications::record_verification(
        &desk.db,
        &coordinator_request("verify-future-aetna"),
        &NewVerification {
            patient_id: &desk.other_patient.patient_id,
            coverage_id: &future_aetna.coverage_id,
            outcome: VerificationOutcome::BenefitsConfirmed,
            verified_on: date("2026-11-03"),
            terminated_on: None,
            source: VerificationSource::Portal,
            reference: Some("AETNA-PRE-VER"),
            annual_max_remaining_cents: None,
            deductible_remaining_cents: None,
        },
    )
    .unwrap();

    let other_today_est = coverage::store_estimate(
        &desk.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "other-est-today",
            request_hash: "other-est-today",
        },
        &NewEstimate {
            chart_id: &desk.other_patient.chart_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-11-03"),
        },
    )
    .unwrap();
    assert_eq!(other_today_est.insurer_cents, Some(50_000));
    assert_eq!(other_today_est.patient_cents, Some(50_000));

    let other_dec_est = coverage::store_estimate(
        &desk.db,
        &CommandRequest {
            user_id: PRAKARI_ACTOR,
            idempotency_key: "other-est-dec",
            request_hash: "other-est-dec",
        },
        &NewEstimate {
            chart_id: &desk.other_patient.chart_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-12-01"),
        },
    )
    .unwrap();
    assert_eq!(other_dec_est.insurer_cents, Some(70_000));
    assert_eq!(other_dec_est.patient_cents, Some(30_000));

    let today_book =
        day_book::day_book(&desk.db, &coordinator, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let other_today_card = today_book
        .appointments
        .iter()
        .find(|entry| entry.appointment_id == other_visit_today)
        .unwrap();
    assert_eq!(other_today_card.plan_name.as_deref(), Some("Delta PPO"));
    assert!(!other_today_card.verify_coverage);
    assert_eq!(
        other_today_card.upcoming_coverage,
        Some(UpcomingCoverage {
            plan_name: "Aetna PPO".to_string(),
            effective_from: date("2026-12-01"),
        })
    );

    let schedule_only = Reader {
        user_id: SCHEDULE_ONLY_USER,
    };
    let withheld_book =
        day_book::day_book(&desk.db, &schedule_only, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let withheld_card = withheld_book
        .appointments
        .iter()
        .find(|entry| entry.appointment_id == other_visit_today)
        .unwrap();
    assert_eq!(withheld_card.plan_name, None);
    assert_eq!(withheld_card.upcoming_coverage, None);

    let dec_book =
        day_book::day_book(&desk.db, &coordinator, PRAKARI_OFFICE, date("2026-12-01")).unwrap();
    let other_dec_card = dec_book
        .appointments
        .iter()
        .find(|entry| entry.appointment_id == other_visit_dec)
        .unwrap();
    assert_eq!(other_dec_card.plan_name.as_deref(), Some("Aetna PPO"));
    assert!(!other_dec_card.verify_coverage);
    assert_eq!(other_dec_card.upcoming_coverage, None);
}

#[test]
fn scan_insurance_card_refuses_unsupported_media_type_and_rolls_back_and_accepts_webp() {
    let desk = setup();
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let html_path = format!("{folder}/bad-card.html");
    let webp_path = format!("{folder}/card.webp");
    desk.share.write(&html_path, HTML_BYTES);
    desk.share.write(&webp_path, WEBP_BYTES);

    let prior_id = registration::add_coverage(
        &desk.db,
        &coordinator_request("prior-for-rollback"),
        &own_primary(&desk.patient, DELTA_PPO, "2026-01-01"),
    )
    .unwrap();

    let refused = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("scan-html"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &html_path,
            side: CoverageCardSide::Front,
        },
    );
    assert!(matches!(
        refused,
        Err(CommandError::Registration(
            RegistrationError::UnsupportedCardMediaType
        ))
    ));

    let coverage_count: i64 = desk
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM coverage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(coverage_count, 1);
    let prior_end: Option<String> = desk
        .db
        .conn()
        .query_row(
            "SELECT effective_to FROM coverage WHERE id = ?1",
            [&prior_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(prior_end, None);
    let doc_count: i64 = desk
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM document", [], |row| row.get(0))
        .unwrap();
    assert_eq!(doc_count, 0);
    let link_count: i64 = desk
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM coverage_document", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(link_count, 0);

    let failed_audits: i64 = desk
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'scan_insurance_card' AND outcome = 'failed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(failed_audits, 1);

    let scanned = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("scan-webp"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &webp_path,
            side: CoverageCardSide::Back,
        },
    )
    .unwrap();
    let media_type: String = desk
        .db
        .conn()
        .query_row(
            "SELECT media_type FROM document WHERE id = ?1",
            [&scanned.document_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(media_type, "image/webp");
}

#[test]
fn scan_insurance_card_and_card_file_reads_enforce_permissions_and_path_safety() {
    let desk = setup();
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let other_folder = chart_folder(&desk.db, &desk.other_patient.chart_id);
    let card_path = format!("{folder}/card.png");
    let other_card_path = format!("{other_folder}/other.png");
    desk.share.write(&card_path, PNG_BYTES);
    desk.share.write(&other_card_path, PNG_BYTES);

    let denied_scan = registration::scan_insurance_card(
        &desk.db,
        &CommandRequest {
            user_id: VIEW_ONLY_USER,
            idempotency_key: "denied-scan",
            request_hash: "denied-scan",
        },
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &card_path,
            side: CoverageCardSide::Front,
        },
    );
    assert!(matches!(
        denied_scan,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit,
            ..
        })
    ));

    let traversal = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("traversal"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &format!("{folder}/../{other_folder}/other.png"),
            side: CoverageCardSide::Front,
        },
    );
    assert!(matches!(
        traversal,
        Err(CommandError::Registration(RegistrationError::Document(
            DocumentError::PathNotRelativeToShare
        )))
    ));

    let foreign_folder = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("foreign-folder"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &other_card_path,
            side: CoverageCardSide::Front,
        },
    );
    assert!(matches!(
        foreign_folder,
        Err(CommandError::Registration(RegistrationError::Document(
            DocumentError::PathOutsideChartFolder
        )))
    ));

    let scanned = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("valid-scan"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &card_path,
            side: CoverageCardSide::Front,
        },
    )
    .unwrap();

    let no_perm = Reader {
        user_id: NO_PERM_USER,
    };
    let denied_file = registration::coverage_card_file(
        &desk.db,
        &no_perm,
        &desk.patient.patient_id,
        &scanned.coverage_id,
        &scanned.document_id,
    );
    assert!(matches!(
        denied_file,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView,
            ..
        })
    ));

    let view_only = Reader {
        user_id: VIEW_ONLY_USER,
    };
    let foreign_patient_read = registration::coverage_card_file(
        &desk.db,
        &view_only,
        &desk.other_patient.patient_id,
        &scanned.coverage_id,
        &scanned.document_id,
    );
    assert!(matches!(
        foreign_patient_read,
        Err(CommandError::Registration(
            RegistrationError::UnknownCoverageCard
        ))
    ));
    let missing_read = registration::coverage_card_file(
        &desk.db,
        &view_only,
        &desk.patient.patient_id,
        UNKNOWN_ID,
        &scanned.document_id,
    );
    assert!(matches!(
        missing_read,
        Err(CommandError::Registration(
            RegistrationError::UnknownCoverageCard
        ))
    ));
}

#[test]
fn scanning_card_with_same_effective_date_as_prior_coverage_is_refused_without_writing_documents() {
    let desk = setup();
    let folder = chart_folder(&desk.db, &desk.patient.chart_id);
    let card_path = format!("{folder}/same-day-overlap.png");
    desk.share.write(&card_path, PNG_BYTES);

    let prior_id = registration::add_coverage(
        &desk.db,
        &coordinator_request("prior-overlap"),
        &own_primary(&desk.patient, DELTA_PPO, "2026-11-01"),
    )
    .unwrap();

    let result = registration::scan_insurance_card(
        &desk.db,
        &coordinator_request("scan-overlap"),
        &NewCoverageCard {
            coverage: own_primary(&desk.patient, GUARDIAN_PPO, "2026-11-01"),
            relative_path: &card_path,
            side: CoverageCardSide::Front,
        },
    );
    assert!(matches!(
        result,
        Err(CommandError::Registration(
            RegistrationError::CoverageOverlaps
        ))
    ));

    let document_count: i64 = desk
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM document", [], |row| row.get(0))
        .unwrap();
    let link_count: i64 = desk
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM coverage_document", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(document_count, 0);
    assert_eq!(link_count, 0);

    let view = registration::registration_view(
        &desk.db,
        &Reader {
            user_id: COORDINATOR_USER,
        },
        &desk.patient.patient_id,
    )
    .unwrap()
    .unwrap();
    assert_eq!(view.coverage.len(), 1);
    assert_eq!(view.coverage[0].coverage_id, prior_id);
    assert_eq!(view.coverage[0].effective_from, date("2026-11-01"));
    assert_eq!(view.coverage[0].effective_to, None);
    assert!(view.coverage[0].card_documents.is_empty());
}
