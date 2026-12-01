use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{DateTime, FixedOffset, NaiveDate};
use prakari::charges;
use prakari::chart_state;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::day_book;
use prakari::db::{Clock, Db};
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::forms::{self, FormFiling, FormType};
use prakari::history::{
    self, AllergyAction, EntryDetails, HistoryAcknowledgmentDetails, HistoryAction,
};
use prakari::local_time::LocalRange;
use prakari::notes::{self, NewRevision, NoteSignature, RevisionDetails};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::prescriptions;
use prakari::record_bundle::{self, RecordBundleError};
use prakari::registration::{self, CoverageOrdinal, NewCoverage, SubscriberRelationship};
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use rusqlite::params;

use crate::common::*;

const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];

const DENTIST_USER: &str = "01JA0000000000000000000701";
const OFFICE_MANAGER_USER: &str = "01JA0000000000000000000702";
const FRONT_DESK_USER: &str = "01JA0000000000000000000703";
const BILLING_USER: &str = "01JA0000000000000000000704";
const HYGIENIST_USER: &str = "01JA0000000000000000000705";
const ACCOUNTANT_USER: &str = "01JA0000000000000000000706";
const TECH_SUPPORT_USER: &str = "01JA0000000000000000000707";
const IMPORTED_CHART_ID: &str = "01JA0000000000000000000719";
const CROWN_CODE_ID: &str = "01JA0000000000000000000720";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-clinical-records-{}-{}",
            std::process::id(),
            NEXT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        Self { root }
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

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn set_clock_to(db: &mut Db, rfc3339: &str) {
    let instant = DateTime::<FixedOffset>::parse_from_rfc3339(rfc3339).unwrap();
    db.set_clock(Clock::Fixed(instant));
}

fn index_columns_on(db: &Db, table: &str) -> BTreeMap<String, Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let names: Vec<String> = statement
        .query_map([table], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = BTreeMap::new();
    for name in names {
        let mut info = db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        let cols: Vec<String> = info
            .query_map([&name], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        out.insert(name, cols);
    }
    out
}

fn seed_crown_code(db: &Db) {
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) \
         VALUES (?1, ?2, 'D2740', 'tooth', 'crown')",
        params![CROWN_CODE_ID, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, 2026, '2026-01-01', 'Crown - porcelain/ceramic', 0)",
        params![CROWN_CODE_ID],
    );
    execute(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, NULL, '2026-01-01', 135000)",
        params![PLAN_SCHEDULE, CROWN_CODE_ID],
    );
    execute(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, NULL, '2026-01-01', 135000)",
        params![PRACTICE_SCHEDULE, CROWN_CODE_ID],
    );
}

fn create_second_patient(books: &Books) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &req(PRAKARI_ACTOR, "second-person"),
        &NewPerson {
            first_name: "Other",
            last_name: "Patient",
            birth_date: Some(date("1985-05-05")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &req(PRAKARI_ACTOR, "second-patient"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    (patient_id, chart_id)
}

#[test]
fn medical_history_acknowledgment_schema_indexes_checks_and_immutability_hold() {
    let books = books();
    let indexes = index_columns_on(&books.db, "medical_history_acknowledgment");
    assert_eq!(
        indexes.get("medical_history_acknowledgment_chart"),
        Some(&vec!["chart_id".to_string()])
    );
    assert_eq!(
        indexes.get("medical_history_acknowledgment_patient"),
        Some(&vec!["patient_id".to_string()])
    );
    assert_eq!(
        indexes.get("medical_history_acknowledgment_signer_person"),
        Some(&vec!["signer_person_id".to_string()])
    );
    assert_eq!(
        indexes.get("medical_history_acknowledgment_recorded_by"),
        Some(&vec!["recorded_by_user_id".to_string()])
    );
    assert_eq!(
        indexes.get("medical_history_acknowledgment_appointment"),
        Some(&vec!["appointment_id".to_string()])
    );
    assert_eq!(
        indexes.get("medical_history_acknowledgment_command"),
        Some(&vec!["command_id".to_string()])
    );

    let ack_id = history::acknowledge_history(
        &books.db,
        &req(PRAKARI_ACTOR, "ack-schema"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: Some(&books.person_id),
            signed_on: Some(service_date()),
            appointment_id: None,
            note: Some("Signed at chair"),
        },
    )
    .unwrap();

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE medical_history_acknowledgment SET signer_name = 'Changed' WHERE id = ?1",
            [&ack_id],
        )
        .unwrap_err();
    assert!(
        update_err
            .to_string()
            .contains("medical history acknowledgment is immutable"),
        "{update_err}"
    );
    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM medical_history_acknowledgment WHERE id = ?1",
            [&ack_id],
        )
        .unwrap_err();
    assert!(
        delete_err
            .to_string()
            .contains("medical history acknowledgment is immutable"),
        "{delete_err}"
    );

    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM medical_history_acknowledgment WHERE id = ?1",
            [&ack_id],
            |row| row.get(0),
        )
        .unwrap();
    let bad_signer = books.db.conn().execute(
        "INSERT INTO medical_history_acknowledgment \
         (id, position, chart_id, patient_id, signer_name, signed_on, acknowledged_at, recorded_by_user_id, command_id) \
         VALUES ('01JA0000000000000000000791', 99, ?1, ?2, '   ', '2026-11-04', '2026-11-04T15:00:00.000Z', ?3, ?4)",
        params![books.chart_id, books.patient_id, PRAKARI_ACTOR, command_id],
    );
    assert!(bad_signer.is_err());

    let bad_date = books.db.conn().execute(
        "INSERT INTO medical_history_acknowledgment \
         (id, position, chart_id, patient_id, signer_name, signed_on, acknowledged_at, recorded_by_user_id, command_id) \
         VALUES ('01JA0000000000000000000792', 100, ?1, ?2, 'Alex Rivera', '11/04/2026', '2026-11-04T15:00:00.000Z', ?3, ?4)",
        params![books.chart_id, books.patient_id, PRAKARI_ACTOR, command_id],
    );
    assert!(bad_date.is_err());

    let (other_patient, _) = create_second_patient(&books);
    let mismatched_chart = books.db.conn().execute(
        "INSERT INTO medical_history_acknowledgment \
         (id, position, chart_id, patient_id, signer_name, signed_on, acknowledged_at, recorded_by_user_id, command_id) \
         VALUES ('01JA0000000000000000000793', 101, ?1, ?2, 'Alex Rivera', '2026-11-04', '2026-11-04T15:00:00.000Z', ?3, ?4)",
        params![books.chart_id, other_patient, PRAKARI_ACTOR, command_id],
    );
    assert!(
        mismatched_chart
            .unwrap_err()
            .to_string()
            .contains("medical history acknowledgment chart must belong to the patient")
    );

    let blank_audit_reason = books.db.conn().execute(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, outcome, reason) \
         VALUES ('01JA0000000000000000000794', 9999, '2026-11-04T15:00:00.000Z', ?1, \
                 'pull_record_bundle', 'patient', ?2, 'success', '  ')",
        params![PRAKARI_ACTOR, books.patient_id],
    );
    assert!(blank_audit_reason.is_err());
}

#[test]
fn medical_history_update_shows_allergy_on_chart_prescription_and_appointment_retains_superseded_date_and_records_acknowledgment()
 {
    let mut books = books();
    insert_user_with_template(&books.db, DENTIST_USER, "Dr. Rivera", "dds");
    insert_user_with_template(&books.db, FRONT_DESK_USER, "Sam Desk", "fd");

    let operatory = "01JA0000000000000000000740";
    insert_prakari_operatory(&books.db, operatory, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for (provider_id, operatory_id) in [(None, Some(operatory)), (Some(PRAKARI_PROVIDER), None)] {
        insert_prakari_availability_rule(
            &books.db,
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
    let slot = LocalRange {
        starts_local: Some("2026-11-04T09:00:00"),
        start_utc_offset: None,
        ends_local: Some("2026-11-04T10:00:00"),
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        &books.db,
        &req(FRONT_DESK_USER, "book-visit"),
        &NewAppointment {
            office_id: PRAKARI_OFFICE,
            patient_id: &books.patient_id,
            visit: slot,
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: slot,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: slot,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    let appt_id = booked.appointment_id;

    set_clock_to(&mut books.db, "2026-11-01T15:00:00Z");
    let med_id = history::record_medication(
        &books.db,
        &req(DENTIST_USER, "med-initial"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Aspirin",
                detail: Some("81 mg daily"),
                source: Some("Patient"),
            },
        },
    )
    .unwrap();

    set_clock_to(&mut books.db, "2026-11-04T16:30:00Z");
    history::record_allergy(
        &books.db,
        &req(DENTIST_USER, "allergy-penicillin"),
        &AllergyAction::Entry(HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Penicillin",
                detail: Some("Hives"),
                source: None,
            },
        }),
    )
    .unwrap();
    history::record_medication(
        &books.db,
        &req(DENTIST_USER, "med-warfarin"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Warfarin",
                detail: Some("5 mg daily"),
                source: Some("Patient"),
            },
        },
    )
    .unwrap();
    history::record_medication(
        &books.db,
        &req(DENTIST_USER, "med-revise"),
        &HistoryAction::Revise {
            id: &med_id,
            details: EntryDetails {
                name: "Aspirin",
                detail: Some("81 mg every other day"),
                source: Some("Cardiology"),
            },
            reason: "Dose changed with new blood thinner",
        },
    )
    .unwrap();
    let ack_id = history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-update"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: Some(&books.person_id),
            signed_on: Some(NaiveDate::from_ymd_opt(2026, 11, 4).unwrap()),
            appointment_id: Some(&appt_id),
            note: Some("Patient reviewed and signed updated allergy and medication list"),
        },
    )
    .unwrap();

    let header = history::chart_header(&books.db, &reader(DENTIST_USER), &books.chart_id).unwrap();
    assert_eq!(header.medical_alerts, vec!["Penicillin".to_string()]);

    let safety = prescriptions::check_safety(
        &books.db,
        &reader(DENTIST_USER),
        &books.chart_id,
        "Amoxicillin",
        None,
        None,
    )
    .unwrap();
    assert!(safety.requires_allergy_override);
    assert!(
        safety
            .allergy_alerts
            .iter()
            .any(|alert| alert.allergen == "Penicillin")
    );

    let book = day_book(
        &books.db,
        &reader(DENTIST_USER),
        PRAKARI_OFFICE,
        NaiveDate::from_ymd_opt(2026, 11, 4).unwrap(),
    )
    .unwrap();
    let visit = book
        .appointments
        .iter()
        .find(|item| item.appointment_id == appt_id)
        .unwrap();
    assert!(visit.medical_alert);
    assert_eq!(visit.patient_id, books.patient_id);

    let med_history =
        history::medical_history(&books.db, &reader(DENTIST_USER), &books.chart_id).unwrap();
    let revised = med_history
        .medications
        .iter()
        .find(|item| item.listed.entry.id == med_id)
        .unwrap();
    assert_eq!(revised.superseded.len(), 1);
    assert_eq!(revised.superseded[0].name, "Aspirin");
    assert_eq!(revised.superseded[0].detail.as_deref(), Some("81 mg daily"));
    assert_eq!(
        revised.superseded[0].superseded_at,
        "2026-11-04T16:30:00.000Z"
    );
    assert_eq!(
        revised.superseded[0].reason,
        "Dose changed with new blood thinner"
    );

    assert_eq!(med_history.acknowledgments.len(), 1);
    let ack = &med_history.acknowledgments[0];
    assert_eq!(ack.id, ack_id);
    assert_eq!(ack.signer_name, "Alex Rivera");
    assert_eq!(
        ack.signer_person_id.as_deref(),
        Some(books.person_id.as_str())
    );
    assert_eq!(ack.signed_on, NaiveDate::from_ymd_opt(2026, 11, 4).unwrap());
    assert_eq!(ack.acknowledged_at, "2026-11-04T16:30:00.000Z");
    assert_eq!(ack.recorded_by_user_id, DENTIST_USER);
    assert_eq!(ack.recorded_by_name, "Dr. Rivera");
    assert!(ack.at_visit);
    assert_eq!(
        ack.note.as_deref(),
        Some("Patient reviewed and signed updated allergy and medication list")
    );
    let stored_appt_id: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT appointment_id FROM medical_history_acknowledgment WHERE id = ?1",
            [&ack_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_appt_id.as_deref(), Some(appt_id.as_str()));
}

#[test]
fn acknowledge_history_refuses_blank_signer_unknown_person_future_date_imported_chart_and_unpermitted_caller()
 {
    let books = books();
    insert_user_with_template(&books.db, DENTIST_USER, "Dr. Rivera", "dds");
    insert_user_with_template(&books.db, FRONT_DESK_USER, "Sam Desk", "fd");

    let denied = history::acknowledge_history(
        &books.db,
        &req(FRONT_DESK_USER, "ack-denied"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: None,
            signed_on: None,
            appointment_id: None,
            note: None,
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));

    let blank = history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-blank"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "   ",
            signer_person_id: None,
            signed_on: None,
            appointment_id: None,
            note: None,
        },
    );
    assert!(matches!(
        blank,
        Err(CommandError::Clinical(
            ClinicalError::AcknowledgmentSignerRequired
        ))
    ));

    let unknown_person = history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-unknown-person"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: Some(MISSING_ID),
            signed_on: None,
            appointment_id: None,
            note: None,
        },
    );
    assert!(matches!(
        unknown_person,
        Err(CommandError::Clinical(
            ClinicalError::UnknownAcknowledgmentSigner
        ))
    ));

    let future = history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-future"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: None,
            signed_on: Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
            appointment_id: None,
            note: None,
        },
    );
    assert!(matches!(
        future,
        Err(CommandError::Clinical(
            ClinicalError::AcknowledgmentDateInFuture
        ))
    ));

    execute(
        &books.db,
        "INSERT INTO chart (id, patient_id, name, role, document_folder) \
         VALUES (?1, ?2, 'Prior office', 'imported', 'imported-folder')",
        params![IMPORTED_CHART_ID, books.patient_id],
    );
    let imported = history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-imported"),
        IMPORTED_CHART_ID,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: None,
            signed_on: None,
            appointment_id: None,
            note: None,
        },
    );
    assert!(matches!(
        imported,
        Err(CommandError::Clinical(
            ClinicalError::ImportedChartIsReadOnly
        ))
    ));
}

#[test]
fn office_manager_pulls_defensible_care_dispute_record_bundle_for_eight_month_old_procedure_with_full_audit_trail()
 {
    let mut books = books();
    let share = Share::new();
    books.db.set_share_root(share.root.clone());
    seed_crown_code(&books.db);
    execute(
        &books.db,
        "UPDATE provider SET npi = '1234567890' WHERE id = ?1",
        params![PRAKARI_PROVIDER],
    );
    execute(
        &books.db,
        "UPDATE practice SET billing_npi = '0987654321', tax_id = '84-1234567' WHERE id = ?1",
        params![PRAKARI_PRACTICE],
    );

    insert_user_with_template(&books.db, DENTIST_USER, "Dr. Elena Vasquez", "dds");
    insert_user_with_template(&books.db, OFFICE_MANAGER_USER, "Morgan Office", "om");
    insert_user_with_template(&books.db, FRONT_DESK_USER, "Sam Desk", "fd");
    insert_user_with_template(&books.db, BILLING_USER, "Pat Billing", "bil");
    insert_user_with_template(&books.db, HYGIENIST_USER, "Taylor RDH", "hyg");
    insert_user_with_template(&books.db, ACCOUNTANT_USER, "Jordan CPA", "acc");
    insert_user_with_template(&books.db, TECH_SUPPORT_USER, "Casey IT", "it");

    let (_other_patient_id, other_chart_id) = create_second_patient(&books);
    let other_proc = clinical::complete_procedure(
        &books.db,
        &req(DENTIST_USER, "other-proc"),
        &CompletedProcedure {
            chart_id: &other_chart_id,
            procedure_code_id: CROWN_CODE_ID,
            service_date: NaiveDate::from_ymd_opt(2026, 3, 4).unwrap(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("19"),
                surfaces: None,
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
    .unwrap();

    set_clock_to(&mut books.db, "2026-03-04T16:00:00Z");
    let eight_months_ago = NaiveDate::from_ymd_opt(2026, 3, 4).unwrap();
    let plan_id = "01JA0000000000000000000730";
    let carrier_id = "01JA0000000000000000000731";
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental')",
        params![carrier_id, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, fee_schedule_id, coinsurance_kind, coinsurance_percent) \
         VALUES (?1, ?2, ?3, 'Premier PPO', ?4, 'percent', 50)",
        params![plan_id, PRAKARI_PRACTICE, carrier_id, PLAN_SCHEDULE],
    );
    let coverage_id = registration::add_coverage(
        &books.db,
        &req(FRONT_DESK_USER, "cov-8m"),
        &NewCoverage {
            patient_id: &books.patient_id,
            insurance_plan_id: plan_id,
            subscriber_person_id: &books.person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some("DD-90123"),
            group_number: Some("GRP-88"),
            ordinal: CoverageOrdinal::Primary,
            effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            demote_existing_primary: false,
        },
    )
    .unwrap();

    let completed = clinical::complete_procedure(
        &books.db,
        &req(DENTIST_USER, "crown-8m"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE_ID,
            service_date: eight_months_ago,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: None,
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
    .unwrap();

    let note_id = notes::add_note_revision(
        &books.db,
        &req(DENTIST_USER, "note-8m"),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body: "S: Fractured cusp #14. O: Pre-op PA taken. A: Needs full coverage crown. P: Porcelain crown seated with good margins.",
        },
        &RevisionDetails {
            appointment_id: None,
            teeth: &["14"],
            reason: None,
        },
    )
    .unwrap();
    let listed_notes =
        notes::chart_notes(&books.db, &reader(DENTIST_USER), &books.chart_id).unwrap();
    let rev_hash = listed_notes
        .iter()
        .find(|n| n.id == note_id)
        .unwrap()
        .revision_hash
        .clone();
    notes::sign_note(
        &books.db,
        &req(DENTIST_USER, "sign-8m"),
        &NoteSignature {
            note_id: &note_id,
            revision_hash: &rev_hash,
        },
    )
    .unwrap();

    let folder: String = books
        .db
        .conn()
        .query_row(
            "SELECT document_folder FROM chart WHERE id = ?1",
            [&books.chart_id],
            |row| row.get(0),
        )
        .unwrap();
    let radiograph_path = format!("{folder}/tooth-14-pa.png");
    share.write(&radiograph_path, PNG_BYTES);
    let doc_id = documents::register_document(
        &books.db,
        &req(DENTIST_USER, "rad-8m"),
        &NewDocument {
            chart_id: &books.chart_id,
            relative_path: &radiograph_path,
            kind: DocumentKind::Radiograph,
            teeth: &["14"],
            procedure_id: Some(&completed.procedure_id),
            provider_id: Some(PRAKARI_PROVIDER),
            acquired_on: Some(eight_months_ago),
        },
    )
    .unwrap();

    let consent_path = format!("{folder}/crown-consent.pdf");
    share.write(&consent_path, PDF_BYTES);
    let filed_consent = forms::file_signed_form(
        &books.db,
        &req(FRONT_DESK_USER, "consent-8m"),
        &FormFiling {
            patient_id: &books.patient_id,
            relative_path: &consent_path,
            form_type: FormType::TreatmentConsent,
            signer_name: "Alex Rivera",
            signer_person_id: Some(&books.person_id),
            signed_on: eight_months_ago,
            filed_from: "front-desk-1",
        },
    )
    .unwrap();

    history::acknowledge_history(
        &books.db,
        &req(DENTIST_USER, "ack-8m"),
        &books.chart_id,
        &HistoryAcknowledgmentDetails {
            signer_name: "Alex Rivera",
            signer_person_id: Some(&books.person_id),
            signed_on: Some(eight_months_ago),
            appointment_id: None,
            note: Some("Pre-crown history confirmed"),
        },
    )
    .unwrap();

    charges::post_charge(
        &books.db,
        &req(BILLING_USER, "charge-8m"),
        &completed.procedure_id,
    )
    .unwrap();
    let claim_id = claims::create_claim(
        &books.db,
        &req(BILLING_USER, "claim-8m"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: &coverage_id,
            procedure_ids: &[&completed.procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &req(BILLING_USER, "submit-8m"), &claim_id).unwrap();

    set_clock_to(&mut books.db, "2026-11-04T17:15:00Z");
    let later_date = NaiveDate::from_ymd_opt(2026, 11, 4).unwrap();
    let later_completed = clinical::complete_procedure(
        &books.db,
        &req(DENTIST_USER, "complete-later-19"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CROWN_CODE_ID,
            service_date: later_date,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("19"),
                surfaces: None,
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
    .unwrap();
    chart_state::chart_state(
        &books.db,
        &reader(DENTIST_USER),
        &books.chart_id,
        later_date,
        None,
    )
    .unwrap();

    let dispute_reason = "Patient questions crown charge from 8 months ago";
    let bundle = record_bundle::pull_record_bundle(
        &books.db,
        &reader(OFFICE_MANAGER_USER),
        &books.patient_id,
        Some(&completed.procedure_id),
        dispute_reason,
    )
    .unwrap();

    assert_eq!(bundle.patient_id, books.patient_id);
    assert_eq!(
        bundle.procedure_id.as_deref(),
        Some(completed.procedure_id.as_str())
    );
    assert_eq!(bundle.as_of, eight_months_ago);
    assert_eq!(bundle.reason, dispute_reason);
    assert_eq!(bundle.pulled_by_user_id, OFFICE_MANAGER_USER);
    assert_eq!(bundle.pulled_by_name, "Morgan Office");

    assert_eq!(bundle.procedures.len(), 2);
    let disputed_proc = bundle
        .procedures
        .iter()
        .find(|proc| proc.id == completed.procedure_id)
        .unwrap();
    assert_eq!(disputed_proc.code, "D2740");
    assert_eq!(disputed_proc.tooth.as_deref(), Some("14"));
    assert_eq!(disputed_proc.service_date, eight_months_ago);
    assert_eq!(disputed_proc.fee_cents, Some(135_000));
    assert!(disputed_proc.selected);
    let later_proc = bundle
        .procedures
        .iter()
        .find(|proc| proc.id == later_completed.procedure_id)
        .unwrap();
    assert_eq!(later_proc.tooth.as_deref(), Some("19"));
    assert!(!later_proc.selected);

    assert_eq!(bundle.chart_state.as_of, eight_months_ago);
    let tooth_14 = bundle
        .chart_state
        .teeth
        .iter()
        .find(|tooth| tooth.tooth == "14")
        .unwrap();
    assert!(
        tooth_14
            .layers
            .iter()
            .any(|layer| layer.kind == "crown" && layer.legend == "completed")
    );
    assert!(
        bundle
            .chart_state
            .teeth
            .iter()
            .all(|tooth| tooth.tooth != "19")
    );

    let unfiltered = record_bundle::pull_record_bundle(
        &books.db,
        &reader(OFFICE_MANAGER_USER),
        &books.patient_id,
        None,
        "Full patient audit",
    )
    .unwrap();
    assert_eq!(unfiltered.chart_state.as_of, later_date);
    assert!(unfiltered.chart_state.teeth.iter().any(|tooth| {
        tooth.tooth == "19"
            && tooth
                .layers
                .iter()
                .any(|layer| layer.kind == "crown" && layer.legend == "completed")
    }));

    assert_eq!(bundle.notes.len(), 1);
    assert_eq!(bundle.notes[0].id, note_id);
    assert!(bundle.notes[0].body.contains("Porcelain crown seated"));
    assert_eq!(
        bundle.notes[0]
            .signed
            .as_ref()
            .map(|sig| sig.signer_name.as_str()),
        Some("Dr. Elena Vasquez")
    );

    assert_eq!(bundle.radiographs.len(), 1);
    assert_eq!(bundle.radiographs[0].id, doc_id);
    assert_eq!(bundle.radiographs[0].kind, "radiograph");
    assert_eq!(bundle.radiographs[0].teeth, vec!["14".to_string()]);
    assert_eq!(bundle.radiographs[0].acquired_on, Some(eight_months_ago));
    assert_eq!(bundle.radiographs[0].checksum.len(), 64);

    assert_eq!(bundle.consents.len(), 1);
    assert_eq!(bundle.consents[0].id, filed_consent.form_signature_id);
    assert_eq!(bundle.consents[0].form_type, "treatment_consent");
    assert_eq!(bundle.consents[0].status, "on_file");
    assert_eq!(
        bundle.consents[0].signer_name.as_deref(),
        Some("Alex Rivera")
    );
    assert_eq!(bundle.consents[0].signed_on, eight_months_ago);
    assert_eq!(bundle.acknowledgments.len(), 1);
    assert_eq!(bundle.acknowledgments[0].signer_name, "Alex Rivera");

    assert_eq!(bundle.claims.len(), 1);
    assert_eq!(bundle.claims[0].claim_id, claim_id);
    assert_eq!(bundle.claims[0].carrier, "Delta Dental");
    assert_eq!(bundle.claims[0].status, "submitted");
    assert_eq!(bundle.claims[0].fee_cents, 135_000);
    assert_eq!(
        bundle.claims[0].lines[0].procedure_id,
        completed.procedure_id
    );

    assert!(bundle.audit_trail.iter().any(|row| row.kind == "view"
        && row.action == "pull_record_bundle"
        && row.user_name == "Morgan Office"
        && row.reason.as_deref() == Some(dispute_reason)
        && !row.occurred_at_local.is_empty()));
    assert!(bundle.audit_trail.iter().any(|row| row.kind == "view"
        && row.action == "chart_state"
        && row.user_name == "Dr. Elena Vasquez"));
    assert!(bundle.audit_trail.iter().any(|row| row.kind == "edit"
        && row.action == "complete_procedure"
        && row.user_name == "Dr. Elena Vasquez"));
    assert!(bundle.audit_trail.iter().any(|row| row.kind == "edit"
        && row.action == "file_signed_form"
        && row.user_name == "Sam Desk"));
    assert!(bundle.audit_trail.iter().any(|row| row.kind == "edit"
        && row.action == "submit_claim_paper"
        && row.user_name == "Pat Billing"));

    for (unauthorized_user, expected_missing) in [
        (DENTIST_USER, Permission::SecurityAuditView),
        (FRONT_DESK_USER, Permission::SecurityAuditView),
        (BILLING_USER, Permission::SecurityAuditView),
        (HYGIENIST_USER, Permission::SecurityAuditView),
        (ACCOUNTANT_USER, Permission::SecurityAuditView),
        (TECH_SUPPORT_USER, Permission::SecurityAuditView),
    ] {
        let refused = record_bundle::pull_record_bundle(
            &books.db,
            &reader(unauthorized_user),
            &books.patient_id,
            None,
            "Trying to pull",
        );
        assert!(matches!(
            refused,
            Err(CommandError::Forbidden { permission }) if permission == expected_missing
        ));
        let denied_count: i64 = books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = ?1 AND action = 'pull_record_bundle' AND outcome = 'denied'",
                [unauthorized_user],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(denied_count, 1);
    }

    let blank_reason = record_bundle::pull_record_bundle(
        &books.db,
        &reader(OFFICE_MANAGER_USER),
        &books.patient_id,
        None,
        "   ",
    );
    assert!(matches!(
        blank_reason,
        Err(CommandError::RecordBundle(RecordBundleError::BlankReason))
    ));

    let unknown_patient = record_bundle::pull_record_bundle(
        &books.db,
        &reader(OFFICE_MANAGER_USER),
        MISSING_ID,
        None,
        "Dispute",
    );
    assert!(matches!(
        unknown_patient,
        Err(CommandError::RecordBundle(
            RecordBundleError::UnknownPatient
        ))
    ));

    let other_patient_proc = record_bundle::pull_record_bundle(
        &books.db,
        &reader(OFFICE_MANAGER_USER),
        &books.patient_id,
        Some(&other_proc.procedure_id),
        "Dispute",
    );
    assert!(matches!(
        other_patient_proc,
        Err(CommandError::RecordBundle(
            RecordBundleError::ProcedureOnAnotherPatient
        ))
    ));
}
