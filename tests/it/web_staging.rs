use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::params;

use crate::common::*;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::organization::ProviderRole;
use prakari::patients::{self, NewPerson};
use prakari::permissions::Permission;
use prakari::preference_zones::{Resource, ZoneWarning};
use prakari::registration::{self, NewRegistration, Registrant};
use prakari::schedule::{BookingError, ReservationRole};
use prakari::web_staging::{
    self, CreatePatientSubmission, MAX_RAW_JSON_BYTES, MatchPersonSubmission, NewWebSubmission,
    SubmissionBooking, WebStagingError, WebSubmissionAction, WebSubmissionEvent, WebSubmissionKind,
    WebSubmissionOutcome, WebSubmissionRefusal, web_submission_allowed_actions,
    web_submission_transition,
};

const PRIMARY_CHAIR: &str = "01JA0000000000000000000092";
const NEW_PATIENT_TYPE: &str = "01JA0000000000000000000093";
const SECOND_CHAIR: &str = "01JA0000000000000000000094";
const FRONT_DESK_USER: &str = "01JA0000000000000000000095";
const EDIT_ONLY_USER: &str = "01JA0000000000000000000096";
const NO_PERM_USER: &str = "01JA0000000000000000000097";
const DENVER_ONLY_USER: &str = "01JA0000000000000000000098";
const UNKNOWN_SUBMISSION: &str = "01JA00000000000000000099ZZ";

fn cmd<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn indexed_columns(db: &prakari::db::Db, table: &str) -> BTreeSet<Vec<String>> {
    let mut list_stmt = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let names: Vec<String> = list_stmt
        .query_map([table], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut sets = BTreeSet::new();
    for name in names {
        let mut info_stmt = db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        let cols: Vec<String> = info_stmt
            .query_map([name], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        sets.insert(cols);
    }
    sets
}

fn setup_staging_fixture() -> prakari::db::Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    insert_user_with_template(&db, FRONT_DESK_USER, "Front Desk", "fd");
    execute(
        &db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        params![PRAKARI_PROVIDER],
    );
    execute(
        &db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) \
         VALUES (?1, ?2, '2020-01-01')",
        params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Op 1', 'chair')",
        params![PRIMARY_CHAIR, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Op 2', 'chair')",
        params![SECOND_CHAIR, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, default_minutes, provider_role, is_hidden) \
         VALUES (?1, ?2, 'New patient exam', '#2563eb', 60, ?3, 0)",
        params![
            NEW_PATIENT_TYPE,
            PRAKARI_PRACTICE,
            ProviderRole::Dentist.as_str()
        ],
    );
    execute(
        &db,
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) \
         VALUES (?1, ?2)",
        params![NEW_PATIENT_TYPE, PRIMARY_CHAIR],
    );
    for weekday in 0..=4 {
        execute(
            &db,
            "INSERT INTO availability_rule \
             (office_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, '08:00', '17:00', '2020-01-01')",
            params![PRAKARI_OFFICE, weekday],
        );
    }
    db
}

#[test]
fn every_web_submission_outcome_and_event_follows_the_transition_table() {
    use WebSubmissionAction as Action;
    use WebSubmissionEvent::{Book, CreatePatient, Decline, MatchExisting};
    use WebSubmissionOutcome::{Booked, CreatedNew, Declined, MatchedExisting, Pending};
    use WebSubmissionRefusal::AlreadyProcessed;

    let expected = [
        (Pending, MatchExisting, Ok(MatchedExisting)),
        (Pending, CreatePatient, Ok(CreatedNew)),
        (Pending, Book, Ok(Booked)),
        (Pending, Decline, Ok(Declined)),
        (MatchedExisting, MatchExisting, Err(AlreadyProcessed)),
        (MatchedExisting, CreatePatient, Err(AlreadyProcessed)),
        (MatchedExisting, Book, Err(AlreadyProcessed)),
        (MatchedExisting, Decline, Err(AlreadyProcessed)),
        (CreatedNew, MatchExisting, Err(AlreadyProcessed)),
        (CreatedNew, CreatePatient, Err(AlreadyProcessed)),
        (CreatedNew, Book, Err(AlreadyProcessed)),
        (CreatedNew, Decline, Err(AlreadyProcessed)),
        (Booked, MatchExisting, Err(AlreadyProcessed)),
        (Booked, CreatePatient, Err(AlreadyProcessed)),
        (Booked, Book, Err(AlreadyProcessed)),
        (Booked, Decline, Err(AlreadyProcessed)),
        (Declined, MatchExisting, Err(AlreadyProcessed)),
        (Declined, CreatePatient, Err(AlreadyProcessed)),
        (Declined, Book, Err(AlreadyProcessed)),
        (Declined, Decline, Err(AlreadyProcessed)),
    ];

    assert_eq!(
        expected.len(),
        WebSubmissionOutcome::ALL.len() * WebSubmissionEvent::ALL.len()
    );
    for (state, event, outcome) in expected {
        assert_eq!(
            web_submission_transition(state, event),
            outcome,
            "state={state:?} event={event:?}"
        );
    }

    assert_eq!(
        web_submission_allowed_actions(Pending),
        vec![
            Action::MatchExisting,
            Action::CreatePatient,
            Action::Decline
        ]
    );
    for terminal in [MatchedExisting, CreatedNew, Booked, Declined] {
        assert!(web_submission_allowed_actions(terminal).is_empty());
    }
}

#[test]
fn web_submission_schema_enforces_checks_unique_key_fk_indexes_and_immutability_triggers() {
    let db = setup_staging_fixture();

    let indexes = indexed_columns(&db, "web_submission");
    for fk_col in [
        "office_id",
        "processed_command_id",
        "matched_person_id",
        "matched_patient_id",
        "booked_appointment_id",
    ] {
        assert!(
            indexes.contains(&vec![fk_col.to_string()]),
            "missing FK index on web_submission.{fk_col}; got {indexes:?}"
        );
    }
    assert!(
        indexes.contains(&vec!["source".to_string(), "external_id".to_string()]),
        "missing UNIQUE(source, external_id) index; got {indexes:?}"
    );

    let insert = |id: &str,
                  source: &str,
                  external_id: &str,
                  kind: &str,
                  raw_json: &str,
                  received_at: &str,
                  processed_command_id: Option<&str>,
                  outcome: &str,
                  matched_person_id: Option<&str>,
                  matched_patient_id: Option<&str>,
                  booked_appointment_id: Option<&str>| {
        db.conn().execute(
            "INSERT INTO web_submission \
             (id, office_id, source, external_id, kind, raw_json, received_at, \
              processed_command_id, outcome, matched_person_id, matched_patient_id, \
              booked_appointment_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                PRAKARI_OFFICE,
                source,
                external_id,
                kind,
                raw_json,
                received_at,
                processed_command_id,
                outcome,
                matched_person_id,
                matched_patient_id,
                booked_appointment_id,
            ],
        )
    };

    let cmd_id = "01JA000000000000000000CM01";
    execute(
        &db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'test_op', 'k1', 'h1', 'r1', '2026-11-03T12:00:00.000Z')",
        params![cmd_id, PRAKARI_ACTOR],
    );
    let person_id = patients::create_person(
        &db,
        &cmd(FRONT_DESK_USER, "schema-person"),
        &NewPerson {
            first_name: "Schema",
            last_name: "Person",
            birth_date: Some(NaiveDate::from_ymd_opt(1990, 1, 1).unwrap()),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();

    assert!(
        insert(
            "01JA000000000000000000WS01",
            "   ",
            "ext-1",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS02",
            "website",
            "   ",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS03",
            "website",
            "ext-3",
            "newsletter",
            "{}",
            "2026-11-03T12:00:00.000Z",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS04",
            "website",
            "ext-4",
            "intake_form",
            "{not-json",
            "2026-11-03T12:00:00.000Z",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS05",
            "website",
            "ext-5",
            "intake_form",
            "{}",
            "",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS06",
            "website",
            "ext-6",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            Some(cmd_id),
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS07",
            "website",
            "ext-7",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            None,
            "declined",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS08",
            "website",
            "ext-8",
            "online_booking",
            "{}",
            "2026-11-03T12:00:00.000Z",
            Some(cmd_id),
            "booked",
            Some(&person_id),
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS09",
            "website",
            "ext-9",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            Some(cmd_id),
            "matched_existing",
            None,
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS10",
            "website",
            "ext-10",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            Some(cmd_id),
            "created_new",
            Some(&person_id),
            None,
            None
        )
        .is_err()
    );
    assert!(
        insert(
            "01JA000000000000000000WS11",
            "website",
            "ext-11",
            "intake_form",
            "{}",
            "2026-11-03T12:00:00.000Z",
            Some(cmd_id),
            "declined",
            Some(&person_id),
            None,
            None
        )
        .is_err()
    );

    insert(
        "01JA000000000000000000WSOK",
        "website",
        "ext-ok",
        "intake_form",
        r#"{"first_name":"Ok"}"#,
        "2026-11-03T12:00:00.000Z",
        None,
        "pending",
        None,
        None,
        None,
    )
    .unwrap();
    assert!(
        insert(
            "01JA000000000000000000WSUP",
            "website",
            "ext-ok",
            "intake_form",
            r#"{"first_name":"Dup"}"#,
            "2026-11-03T12:00:00.000Z",
            None,
            "pending",
            None,
            None,
            None
        )
        .is_err()
    );
    insert(
        "01JA000000000000000000WSOT",
        "kiosk",
        "ext-ok",
        "intake_form",
        r#"{"first_name":"OtherSource"}"#,
        "2026-11-03T12:00:00.000Z",
        None,
        "pending",
        None,
        None,
        None,
    )
    .unwrap();

    let mutate_raw = db.conn().execute(
        "UPDATE web_submission SET raw_json = '{}' WHERE id = '01JA000000000000000000WSOK'",
        [],
    );
    assert!(mutate_raw.is_err());

    let delete_pending = db.conn().execute(
        "DELETE FROM web_submission WHERE id = '01JA000000000000000000WSOK'",
        [],
    );
    assert!(delete_pending.is_err());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);
}

#[test]
fn staging_intake_and_booking_creates_zero_patient_or_schedule_rows_and_validates_input() {
    let db = setup_staging_fixture();

    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM chart"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM resource_reservation"), 0);

    let intake = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "form-001",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"first_name":"Maya","last_name":"Chen","birth_date":"1991-04-12"}"#,
        },
    )
    .unwrap();
    assert!(!intake.deduplicated);

    let booking = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "patient_portal",
            external_id: "book-001",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Owen","last_name":"Diaz","requested_slot":"2026-11-12T09:00:00"}"#,
        },
    )
    .unwrap();
    assert!(!booking.deduplicated);

    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM chart"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM resource_reservation"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'stage_web_submission' AND target_table = 'web_submission' \
               AND outcome = 'success'"
        ),
        2
    );

    let bad_office = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: "missing-office",
            source: "website",
            external_id: "bad-office",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"ok":true}"#,
        },
    );
    assert!(matches!(
        bad_office,
        Err(CommandError::WebStaging(WebStagingError::UnknownOffice))
    ));

    let blank_source = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "   ",
            external_id: "bad-source",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"ok":true}"#,
        },
    );
    assert!(matches!(
        blank_source,
        Err(CommandError::WebStaging(WebStagingError::SourceRequired))
    ));

    let blank_ext = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "   ",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"ok":true}"#,
        },
    );
    assert!(matches!(
        blank_ext,
        Err(CommandError::WebStaging(
            WebStagingError::ExternalIdRequired
        ))
    ));

    let array_json = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "array-json",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: "[1,2,3]",
        },
    );
    assert!(matches!(
        array_json,
        Err(CommandError::WebStaging(WebStagingError::InvalidRawJson))
    ));

    let broken_json = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "broken-json",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: "{broken",
        },
    );
    assert!(matches!(
        broken_json,
        Err(CommandError::WebStaging(WebStagingError::InvalidRawJson))
    ));

    let oversized_body = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_RAW_JSON_BYTES));
    let oversized = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "huge-json",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: &oversized_body,
        },
    );
    assert!(matches!(
        oversized,
        Err(CommandError::WebStaging(WebStagingError::PayloadTooLarge))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);
}

#[test]
fn duplicate_source_and_external_id_is_stored_once() {
    let db = setup_staging_fixture();
    let original_json = r#"{"first_name":"Maya","note":"first"}"#;
    let first = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "dup-42",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: original_json,
        },
    )
    .unwrap();
    assert!(!first.deduplicated);

    let duplicate = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "dup-42",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Maya","note":"resent"}"#,
        },
    )
    .unwrap();
    assert!(duplicate.deduplicated);
    assert_eq!(duplicate.id, first.id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 1);

    let stored = web_staging::get_web_submission(&db, &reader(FRONT_DESK_USER), &first.id).unwrap();
    assert_eq!(stored.raw_json, original_json);

    let other_source = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "kiosk",
            external_id: "dup-42",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Maya"}"#,
        },
    )
    .unwrap();
    assert!(!other_source.deduplicated);
    assert_ne!(other_source.id, first.id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);
}

#[test]
fn staff_processing_create_patient_links_processed_command_id_and_enforces_booking_rules() {
    let db = setup_staging_fixture();
    let sub1 = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "create-1",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Elena","last_name":"Vance","birth_date":"1988-06-14"}"#,
        },
    )
    .unwrap();

    let outside_hours = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "outside-hours"),
        &CreatePatientSubmission {
            submission_id: &sub1.id,
            person: NewPerson {
                first_name: "Elena",
                last_name: "Vance",
                birth_date: Some(NaiveDate::from_ymd_opt(1988, 6, 14).unwrap()),
                mobile_phone: Some("303-555-0199"),
                email: Some("elena@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T18:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    );
    assert!(matches!(
        outside_hours,
        Err(CommandError::Booking(BookingError::NotAvailable {
            role: ReservationRole::Operatory
        }))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 0);

    let wrong_chair = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "wrong-chair"),
        &CreatePatientSubmission {
            submission_id: &sub1.id,
            person: NewPerson {
                first_name: "Elena",
                last_name: "Vance",
                birth_date: Some(NaiveDate::from_ymd_opt(1988, 6, 14).unwrap()),
                mobile_phone: Some("303-555-0199"),
                email: Some("elena@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T09:00:00",
                minutes: 60,
                operatory_id: SECOND_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    );
    assert!(matches!(
        wrong_chair,
        Err(CommandError::Booking(
            BookingError::OperatoryNotCapable { .. }
        ))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 0);

    let processed = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "create-and-book-1"),
        &CreatePatientSubmission {
            submission_id: &sub1.id,
            person: NewPerson {
                first_name: "Elena",
                last_name: "Vance",
                birth_date: Some(NaiveDate::from_ymd_opt(1988, 6, 14).unwrap()),
                mobile_phone: Some("303-555-0199"),
                email: Some("elena@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T09:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    )
    .unwrap();
    assert_eq!(processed.submission.outcome, WebSubmissionOutcome::Booked);
    assert_eq!(
        processed.submission.processed_command_id.as_deref(),
        Some(processed.command_id.as_str())
    );
    assert_eq!(
        processed.submission.matched_person_id.as_deref(),
        Some(processed.matched_person_id.as_str())
    );
    assert!(processed.matched_patient_id.is_some());
    assert!(processed.chart_id.is_some());
    let appt_id = processed.booked_appointment_id.as_deref().unwrap();

    let appt_command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM appointment_event WHERE appointment_id = ?1 LIMIT 1",
            [appt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(appt_command_id, processed.command_id);

    let audit_action: String = db
        .conn()
        .query_row(
            "SELECT action FROM audit_event WHERE command_id = ?1 AND target_table = 'web_submission'",
            [&processed.command_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_action, "process_web_submission_create_patient");

    let replayed = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "create-and-book-1"),
        &CreatePatientSubmission {
            submission_id: &sub1.id,
            person: NewPerson {
                first_name: "Elena",
                last_name: "Vance",
                birth_date: Some(NaiveDate::from_ymd_opt(1988, 6, 14).unwrap()),
                mobile_phone: Some("303-555-0199"),
                email: Some("elena@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T09:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    )
    .unwrap();
    assert_eq!(replayed.command_id, processed.command_id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 1);

    let reprocess = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "create-and-book-again"),
        &CreatePatientSubmission {
            submission_id: &sub1.id,
            person: NewPerson {
                first_name: "Elena",
                last_name: "Vance",
                birth_date: Some(NaiveDate::from_ymd_opt(1988, 6, 14).unwrap()),
                mobile_phone: None,
                email: None,
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: None,
        },
    );
    assert!(matches!(
        reprocess,
        Err(CommandError::WebStaging(
            WebStagingError::SubmissionAlreadyProcessed
        ))
    ));

    let sub2 = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "create-overlap",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Sam","last_name":"Reyes"}"#,
        },
    )
    .unwrap();
    let overlap = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "overlap-attempt"),
        &CreatePatientSubmission {
            submission_id: &sub2.id,
            person: NewPerson {
                first_name: "Sam",
                last_name: "Reyes",
                birth_date: Some(NaiveDate::from_ymd_opt(1992, 3, 22).unwrap()),
                mobile_phone: None,
                email: None,
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T09:30:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    );
    assert!(matches!(
        overlap,
        Err(CommandError::Booking(
            BookingError::ResourceAlreadyReserved { .. }
        ))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 1);
    let sub2_view =
        web_staging::get_web_submission(&db, &reader(FRONT_DESK_USER), &sub2.id).unwrap();
    assert_eq!(sub2_view.outcome, WebSubmissionOutcome::Pending);
    assert_eq!(sub2_view.processed_command_id, None);
}

#[test]
fn staff_processing_match_person_links_existing_person_and_optional_booking() {
    let db = setup_staging_fixture();
    let person_only_id = patients::create_person(
        &db,
        &cmd(FRONT_DESK_USER, "non-patient-person"),
        &NewPerson {
            first_name: "Clara",
            last_name: "Bell",
            birth_date: Some(NaiveDate::from_ymd_opt(1980, 9, 1).unwrap()),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let registered = registration::register_patient(
        &db,
        &cmd(FRONT_DESK_USER, "existing-patient"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Noah",
                last_name: "Grant",
                birth_date: Some(NaiveDate::from_ymd_opt(1985, 2, 20).unwrap()),
                mobile_phone: Some("303-555-0111"),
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
    .unwrap();

    let sub1 = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "kiosk",
            external_id: "match-person-only",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"first_name":"Clara","last_name":"Bell"}"#,
        },
    )
    .unwrap();
    let needs_patient = web_staging::process_web_submission_match_person(
        &db,
        &cmd(FRONT_DESK_USER, "book-non-patient"),
        &MatchPersonSubmission {
            submission_id: &sub1.id,
            person_id: &person_only_id,
            patient_id: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T10:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    );
    assert!(matches!(
        needs_patient,
        Err(CommandError::WebStaging(
            WebStagingError::PatientRequiredForBooking
        ))
    ));

    let matched = web_staging::process_web_submission_match_person(
        &db,
        &cmd(FRONT_DESK_USER, "match-clara"),
        &MatchPersonSubmission {
            submission_id: &sub1.id,
            person_id: &person_only_id,
            patient_id: None,
            booking: None,
        },
    )
    .unwrap();
    assert_eq!(
        matched.submission.outcome,
        WebSubmissionOutcome::MatchedExisting
    );
    assert_eq!(matched.matched_person_id, person_only_id);
    assert_eq!(matched.matched_patient_id, None);
    assert_eq!(matched.booked_appointment_id, None);
    assert_eq!(
        matched.submission.processed_command_id.as_deref(),
        Some(matched.command_id.as_str())
    );

    let sub2 = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "patient_portal",
            external_id: "match-and-book",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Noah","last_name":"Grant"}"#,
        },
    )
    .unwrap();
    let mismatch = web_staging::process_web_submission_match_person(
        &db,
        &cmd(FRONT_DESK_USER, "mismatch-patient"),
        &MatchPersonSubmission {
            submission_id: &sub2.id,
            person_id: &person_only_id,
            patient_id: Some(&registered.patient_id),
            booking: None,
        },
    );
    assert!(matches!(
        mismatch,
        Err(CommandError::WebStaging(
            WebStagingError::PatientPersonMismatch
        ))
    ));

    let booked = web_staging::process_web_submission_match_person(
        &db,
        &cmd(FRONT_DESK_USER, "match-noah-book"),
        &MatchPersonSubmission {
            submission_id: &sub2.id,
            person_id: &registered.person_id,
            patient_id: Some(&registered.patient_id),
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T11:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    )
    .unwrap();
    assert_eq!(booked.submission.outcome, WebSubmissionOutcome::Booked);
    assert_eq!(booked.matched_person_id, registered.person_id);
    assert_eq!(
        booked.matched_patient_id.as_deref(),
        Some(registered.patient_id.as_str())
    );
    assert_eq!(
        booked.chart_id.as_deref(),
        Some(registered.chart_id.as_str())
    );
    let appt_id = booked.booked_appointment_id.as_deref().unwrap();
    let event_command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM appointment_event WHERE appointment_id = ?1 LIMIT 1",
            [appt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(event_command_id, booked.command_id);
}

#[test]
fn declining_web_submission_retains_payload_audits_reason_and_blocks_reprocessing() {
    let db = setup_staging_fixture();
    let payload = r#"{"spam":true,"email":"bot@example.invalid"}"#;
    let staged = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "spam-99",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: payload,
        },
    )
    .unwrap();

    let blank = web_staging::decline_web_submission(
        &db,
        &cmd(FRONT_DESK_USER, "decline-blank"),
        &staged.id,
        "   ",
    );
    assert!(matches!(
        blank,
        Err(CommandError::WebStaging(WebStagingError::ReasonRequired))
    ));

    let declined = web_staging::decline_web_submission(
        &db,
        &cmd(FRONT_DESK_USER, "decline-spam"),
        &staged.id,
        "  Automated spam bot submission  ",
    )
    .unwrap();
    assert_eq!(declined.outcome, WebSubmissionOutcome::Declined);
    assert!(declined.processed_command_id.is_some());
    assert!(declined.allowed_actions.is_empty());
    assert_eq!(declined.raw_json, payload);

    let audit_reason: Option<String> = db
        .conn()
        .query_row(
            "SELECT reason FROM audit_event \
             WHERE command_id = ?1 AND action = 'decline_web_submission'",
            [declined.processed_command_id.as_deref().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit_reason.as_deref(),
        Some("Automated spam bot submission")
    );

    assert!(
        db.conn()
            .execute("DELETE FROM web_submission WHERE id = ?1", [&staged.id])
            .is_err()
    );

    let decline_again = web_staging::decline_web_submission(
        &db,
        &cmd(FRONT_DESK_USER, "decline-again"),
        &staged.id,
        "Duplicate decline",
    );
    assert!(matches!(
        decline_again,
        Err(CommandError::WebStaging(
            WebStagingError::SubmissionAlreadyProcessed
        ))
    ));
}

#[test]
fn web_staging_permissions_office_scoping_and_denied_audits_are_enforced_before_lookup() {
    let db = setup_staging_fixture();
    insert_prakari_chicago_office(&db);
    insert_user(&db, NO_PERM_USER, "No Perms");
    insert_user(&db, EDIT_ONLY_USER, "Edit Only");
    create_role(
        &db,
        "edit-only-role",
        "Edit Only",
        &[Permission::PatientView, Permission::PatientEdit],
    );
    assign_role(&db, EDIT_ONLY_USER, "edit-only-role", None);

    insert_user(&db, DENVER_ONLY_USER, "Denver Only");
    create_role(
        &db,
        "denver-only-role",
        "Denver Only",
        &[Permission::PatientView, Permission::PatientEdit],
    );
    assign_role(
        &db,
        DENVER_ONLY_USER,
        "denver-only-role",
        Some(PRAKARI_OFFICE),
    );

    let denver_sub = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "denver-1",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"office":"denver"}"#,
        },
    )
    .unwrap();
    let chicago_sub = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_CHICAGO_OFFICE,
            source: "website",
            external_id: "chicago-1",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"office":"chicago"}"#,
        },
    )
    .unwrap();

    for target_id in [&denver_sub.id[..], UNKNOWN_SUBMISSION] {
        let denied = web_staging::get_web_submission(&db, &reader(NO_PERM_USER), target_id);
        assert!(matches!(
            denied,
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
    }
    assert_eq!(
        count(
            &db,
            &format!(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = '{NO_PERM_USER}' AND outcome = 'denied' \
                   AND permission = 'patient.view'"
            )
        ),
        2
    );

    assert_eq!(
        web_staging::list_web_submissions(&db, &reader(DENVER_ONLY_USER), PRAKARI_OFFICE, None)
            .unwrap()
            .len(),
        1
    );
    assert!(matches!(
        web_staging::list_web_submissions(
            &db,
            &reader(DENVER_ONLY_USER),
            PRAKARI_CHICAGO_OFFICE,
            None
        ),
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    assert!(
        web_staging::get_web_submission(&db, &reader(DENVER_ONLY_USER), &denver_sub.id).is_ok()
    );
    for blocked_id in [&chicago_sub.id[..], UNKNOWN_SUBMISSION] {
        assert!(matches!(
            web_staging::get_web_submission(&db, &reader(DENVER_ONLY_USER), blocked_id),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
    }

    for target_id in [&denver_sub.id[..], UNKNOWN_SUBMISSION] {
        let missing_book = web_staging::process_web_submission_create_patient(
            &db,
            &cmd(EDIT_ONLY_USER, &format!("book-denied-{target_id}")),
            &CreatePatientSubmission {
                submission_id: target_id,
                person: NewPerson {
                    first_name: "No",
                    last_name: "Book",
                    birth_date: Some(NaiveDate::from_ymd_opt(1990, 1, 1).unwrap()),
                    mobile_phone: None,
                    email: None,
                },
                responsible_person_id: None,
                duplicate_override: None,
                referral_source_id: None,
                referral_note: None,
                referring_provider_id: None,
                incoming_referral_reason: None,
                booking: Some(SubmissionBooking {
                    appointment_type_id: NEW_PATIENT_TYPE,
                    starts_local: "2026-11-12T09:00:00",
                    minutes: 60,
                    operatory_id: PRIMARY_CHAIR,
                    provider_id: PRAKARI_PROVIDER,
                    exam_dentist_id: None,
                    double_booking_override: None,
                    reliability_override: None,
                }),
            },
        );
        assert!(matches!(
            missing_book,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleBook
            })
        ));
    }
    assert_eq!(
        count(
            &db,
            &format!(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = '{EDIT_ONLY_USER}' AND outcome = 'denied' \
                   AND permission = 'schedule.book'"
            )
        ),
        2
    );

    let denied_decline = web_staging::decline_web_submission(
        &db,
        &cmd(NO_PERM_USER, "denied-decline"),
        &denver_sub.id,
        "Spam",
    );
    assert!(matches!(
        denied_decline,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit
        })
    ));
}

#[test]
fn stage_web_submission_idempotency_keys_do_not_collide_across_delimiter_boundaries() {
    let db = setup_staging_fixture();

    let first = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "portal:v1",
            external_id: "123",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"form":"intake-a"}"#,
        },
    )
    .unwrap();
    assert!(!first.deduplicated);

    let second = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "portal",
            external_id: "v1:123",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"form":"intake-b"}"#,
        },
    )
    .unwrap();
    assert!(!second.deduplicated);
    assert_ne!(first.id, second.id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);

    let duplicate_different_body = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "portal:v1",
            external_id: "123",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"form":"intake-a-retried-with-extra-field"}"#,
        },
    )
    .unwrap();
    assert!(duplicate_different_body.deduplicated);
    assert_eq!(duplicate_different_body.id, first.id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM web_submission"), 2);
}

#[test]
fn processing_create_patient_without_booking_sets_created_new_and_links_command() {
    let db = setup_staging_fixture();
    let staged = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "intake-create-only",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: r#"{"first_name":"Nora","last_name":"Chen","birth_date":"1992-04-08"}"#,
        },
    )
    .unwrap();

    let processed = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "create-only-1"),
        &CreatePatientSubmission {
            submission_id: &staged.id,
            person: NewPerson {
                first_name: "Nora",
                last_name: "Chen",
                birth_date: Some(NaiveDate::from_ymd_opt(1992, 4, 8).unwrap()),
                mobile_phone: Some("303-555-0144"),
                email: Some("nora@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: None,
        },
    )
    .unwrap();

    assert_eq!(
        processed.submission.outcome,
        WebSubmissionOutcome::CreatedNew
    );
    assert_eq!(
        processed.submission.processed_command_id.as_deref(),
        Some(processed.command_id.as_str())
    );
    assert_eq!(
        processed.submission.matched_person_id.as_deref(),
        Some(processed.matched_person_id.as_str())
    );
    assert!(processed.matched_patient_id.is_some());
    assert!(processed.chart_id.is_some());
    assert!(processed.booked_appointment_id.is_none());
    assert!(processed.warnings.is_empty());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM patient"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM appointment"), 0);

    let reloaded =
        web_staging::get_web_submission(&db, &reader(FRONT_DESK_USER), &staged.id).unwrap();
    assert_eq!(reloaded.outcome, WebSubmissionOutcome::CreatedNew);
    assert_eq!(
        reloaded.processed_command_id.as_deref(),
        Some(processed.command_id.as_str())
    );
    assert!(reloaded.allowed_actions.is_empty());

    let repeat = web_staging::decline_web_submission(
        &db,
        &cmd(FRONT_DESK_USER, "decline-after-create-only"),
        &staged.id,
        "Late decline",
    );
    assert!(matches!(
        repeat,
        Err(CommandError::WebStaging(
            WebStagingError::SubmissionAlreadyProcessed
        ))
    ));
}

#[test]
fn booking_a_submission_in_a_mismatched_preference_zone_returns_warnings() {
    let db = setup_staging_fixture();
    const CROWN_TYPE: &str = "01JA0000000000000000000099";
    execute(
        &db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, default_minutes, provider_role, is_hidden) \
         VALUES (?1, ?2, 'Crown prep', '#dc2626', 60, ?3, 0)",
        params![CROWN_TYPE, PRAKARI_PRACTICE, ProviderRole::Dentist.as_str()],
    );
    execute(
        &db,
        "INSERT INTO schedule_zone \
         (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, 4, '08:00', '12:00', '2020-01-01')",
        params![PRAKARI_OFFICE, PRIMARY_CHAIR, CROWN_TYPE],
    );

    let staged = web_staging::stage_web_submission(
        &db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "zone-warning-1",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: r#"{"first_name":"Owen","last_name":"Park","birth_date":"1984-09-21"}"#,
        },
    )
    .unwrap();

    let processed = web_staging::process_web_submission_create_patient(
        &db,
        &cmd(FRONT_DESK_USER, "book-in-mismatched-zone"),
        &CreatePatientSubmission {
            submission_id: &staged.id,
            person: NewPerson {
                first_name: "Owen",
                last_name: "Park",
                birth_date: Some(NaiveDate::from_ymd_opt(1984, 9, 21).unwrap()),
                mobile_phone: Some("303-555-0188"),
                email: Some("owen@example.com"),
            },
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
            booking: Some(SubmissionBooking {
                appointment_type_id: NEW_PATIENT_TYPE,
                starts_local: "2026-11-12T09:00:00",
                minutes: 60,
                operatory_id: PRIMARY_CHAIR,
                provider_id: PRAKARI_PROVIDER,
                exam_dentist_id: None,
                double_booking_override: None,
                reliability_override: None,
            }),
        },
    )
    .unwrap();

    assert_eq!(processed.submission.outcome, WebSubmissionOutcome::Booked);
    assert!(processed.booked_appointment_id.is_some());
    assert_eq!(
        processed.warnings,
        vec![ZoneWarning::TypeMismatch {
            resource: Resource::Operatory(PRIMARY_CHAIR.to_string()),
        }]
    );
}
