use crate::common::*;
use chrono::{Duration, TimeZone};
use chrono_tz::America::Denver;
use prakari::clinical::{self, CompletedProcedure};
use prakari::closures;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::communication::{self, CommunicationChannel, CommunicationPreferenceInput};
use prakari::db::Clock;
use prakari::lists;
use prakari::local_time::LocalRange;
use prakari::messaging::{
    self, ConsentSource, ConsentStatus, MessagingChannel, MessagingError, MessagingPurpose,
    NewMessagingConsent, NewPatientMessage,
};
use prakari::outreach::{self, ContactOutcome, ContactPurpose, OutreachReason};
use prakari::patients::{
    self, ContactKind, ContactUse, NewContactPoint, NewPerson, PersonDetails, PersonError, Sex,
};
use prakari::permissions::Permission;
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts::Tender;
use prakari::reports::catalog;
use prakari::reports::model::ReportRequest;
use prakari::schedule::{self, CancelReason, NewAppointment, ResourceSegment};
use prakari::waitlist_policy::{self, NewWaitlistEntry, PracticePolicies, WaitlistPriority};

const CHECK_FAILED: &str = "CHECK constraint failed";
const CONSENT_IMMUTABLE: &str = "messaging consent is immutable";
const STAMP: &str = "2026-11-23T19:00:00.000Z";
const VIEW_ONLY: &str = "01JA0000000000000000000810";
const EDIT_ONLY: &str = "01JA0000000000000000000811";
const SECOND_STAFF: &str = "01JA0000000000000000000812";
const CHAIR: &str = "01JA0000000000000000000820";
const EXAM: &str = "01JA0000000000000000000821";

fn command_row(books: &Books, id: &str) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'set_person_details', ?1, 'hash', '', ?3)",
        rusqlite::params![id, PRAKARI_ACTOR, STAMP],
    );
}

fn index_columns(books: &Books, index: &str) -> Vec<String> {
    books
        .db
        .conn()
        .prepare(&format!(
            "SELECT name FROM pragma_index_info('{index}') ORDER BY seqno"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn outbox_count(books: &Books) -> i64 {
    books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM outbox_message", [], |row| row.get(0))
        .unwrap()
}

fn audit_count_for(books: &Books, action: &str, outcome: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = ?2",
            [action, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

fn last_audit_outcome(
    books: &Books,
    user_id: &str,
) -> (String, String, Option<String>, Option<String>) {
    books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, permission, patient_id FROM audit_event \
             WHERE user_id = ?1 ORDER BY position DESC LIMIT 1",
            [user_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn seed_due_recall_patient(books: &Books, tag: &str, first: &str, last: &str) -> (String, String) {
    execute(
        &books.db,
        "INSERT OR IGNORE INTO recall_setting (practice_id, interval_months) VALUES (?1, 6)",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT OR IGNORE INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    let (patient_id, person_id) = new_patient(&books.db, tag, first, last);
    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    execute(
        &books.db,
        "UPDATE patient SET home_office_id = ?1, recall_interval_months = 6 WHERE id = ?2",
        [PRAKARI_OFFICE, &patient_id],
    );
    clinical::complete_procedure(
        &books.db,
        &request(&format!("prophy-{tag}"), &format!("prophy-{tag}")),
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: CODE,
            service_date: date("2026-01-10"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    (patient_id, person_id)
}

fn setup_booking_schedule(books: &Books) {
    insert_prakari_operatory(&books.db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: None,
                operatory_id: Some(CHAIR),
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    execute(
        &books.db,
        "INSERT OR IGNORE INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, 'Exam', '#0f766e')",
        [EXAM, PRAKARI_PRACTICE],
    );
}

fn book_unconfirmed_visit(
    books: &Books,
    key: &str,
    patient_id: &str,
    start: &'static str,
    end: &'static str,
) -> String {
    let range = |s: &'static str, e: &'static str| LocalRange {
        starts_local: Some(s),
        ends_local: Some(e),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(start, end),
            operatory: Some(ResourceSegment {
                resource_id: CHAIR,
                range: range(start, end),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range(start, end),
            }),
            hygienist: None,
            appointment_type_id: Some(EXAM),
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn person_contact_point_and_messaging_consent_schema_checks_indexes_and_immutability() {
    let books = books();
    command_row(&books, "cmd-schema-1");

    for (index, expected) in [
        ("contact_point_person", vec!["person_id"]),
        ("contact_point_command", vec!["command_id"]),
        (
            "messaging_consent_person",
            vec!["person_id", "channel", "purpose", "position"],
        ),
        ("messaging_consent_recorded_by", vec!["recorded_by_user_id"]),
        ("messaging_consent_command", vec!["command_id"]),
    ] {
        assert_eq!(index_columns(&books, index), expected, "{index}");
    }

    for valid_sex in ["female", "male", "other"] {
        books
            .db
            .conn()
            .execute(
                "UPDATE person SET sex = ?2 WHERE id = ?1",
                rusqlite::params![&books.person_id, valid_sex],
            )
            .unwrap();
    }
    for bad_sex in ["F", "M", "X", "U", "Z", "unknown", ""] {
        let failure = books
            .db
            .conn()
            .execute(
                "UPDATE person SET sex = ?2 WHERE id = ?1",
                rusqlite::params![&books.person_id, bad_sex],
            )
            .unwrap_err()
            .to_string();
        assert!(failure.contains(CHECK_FAILED), "{bad_sex}: {failure}");
    }

    books
        .db
        .conn()
        .execute(
            "UPDATE person SET birth_date = '1990-05-10' WHERE id = ?1",
            [&books.person_id],
        )
        .unwrap();
    for bad_deceased in ["2026-1-5", "2026/11/15", "abcd-ef-gh", "1990-05-09"] {
        let failure = books
            .db
            .conn()
            .execute(
                "UPDATE person SET deceased_on = ?2 WHERE id = ?1",
                rusqlite::params![&books.person_id, bad_deceased],
            )
            .unwrap_err()
            .to_string();
        assert!(failure.contains(CHECK_FAILED), "{bad_deceased}: {failure}");
    }
    books
        .db
        .conn()
        .execute(
            "UPDATE person SET deceased_on = '1990-05-10' WHERE id = ?1",
            [&books.person_id],
        )
        .unwrap();

    for (case, kind, value, use_kind, rank, from, to) in [
        (
            "bad_kind",
            "fax",
            "5551234567",
            "mobile",
            1,
            "2026-01-01",
            None,
        ),
        ("empty_value", "phone", "", "mobile", 1, "2026-01-01", None),
        (
            "blank_value",
            "phone",
            "   ",
            "mobile",
            1,
            "2026-01-01",
            None,
        ),
        (
            "bad_use",
            "phone",
            "5551234567",
            "other",
            1,
            "2026-01-01",
            None,
        ),
        (
            "zero_rank",
            "phone",
            "5551234567",
            "mobile",
            0,
            "2026-01-01",
            None,
        ),
        (
            "bad_from",
            "phone",
            "5551234567",
            "mobile",
            1,
            "2026-1-1",
            None,
        ),
        (
            "bad_to_shape",
            "phone",
            "5551234567",
            "mobile",
            1,
            "2026-01-01",
            Some("2026-2-1"),
        ),
        (
            "to_before_from",
            "phone",
            "5551234567",
            "mobile",
            1,
            "2026-05-10",
            Some("2026-05-09"),
        ),
    ] {
        let failure = books
            .db
            .conn()
            .execute(
                "INSERT INTO contact_point \
                 (id, person_id, kind, value, use, rank, effective_from, effective_to, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'cmd-schema-1')",
                rusqlite::params![
                    case,
                    &books.person_id,
                    kind,
                    value,
                    use_kind,
                    rank,
                    from,
                    to
                ],
            )
            .unwrap_err()
            .to_string();
        assert!(failure.contains(CHECK_FAILED), "{case}: {failure}");
    }

    for (case, pos, channel, purpose, status, recorded_at, source) in [
        (
            "zero_pos",
            0,
            "sms",
            "appointment_reminders",
            "granted",
            STAMP,
            "verbal_front_desk",
        ),
        (
            "bad_channel",
            1,
            "mail",
            "appointment_reminders",
            "granted",
            STAMP,
            "verbal_front_desk",
        ),
        (
            "bad_purpose",
            1,
            "sms",
            "billing",
            "granted",
            STAMP,
            "verbal_front_desk",
        ),
        (
            "bad_status",
            1,
            "sms",
            "recall",
            "pending",
            STAMP,
            "verbal_front_desk",
        ),
        (
            "empty_recorded_at",
            1,
            "sms",
            "recall",
            "granted",
            "",
            "verbal_front_desk",
        ),
        (
            "bad_source",
            1,
            "sms",
            "marketing",
            "revoked",
            STAMP,
            "email",
        ),
    ] {
        let failure = books
            .db
            .conn()
            .execute(
                "INSERT INTO messaging_consent \
                 (id, position, person_id, channel, purpose, status, recorded_at, source, recorded_by_user_id, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'cmd-schema-1')",
                rusqlite::params![
                    case,
                    pos,
                    &books.person_id,
                    channel,
                    purpose,
                    status,
                    recorded_at,
                    source,
                    PRAKARI_ACTOR
                ],
            )
            .unwrap_err()
            .to_string();
        assert!(failure.contains(CHECK_FAILED), "{case}: {failure}");
    }

    books
        .db
        .conn()
        .execute(
            "INSERT INTO messaging_consent \
             (id, position, person_id, channel, purpose, status, recorded_at, source, recorded_by_user_id, command_id) \
             VALUES ('mc-1', 1, ?1, 'sms', 'appointment_reminders', 'granted', ?2, 'verbal_front_desk', ?3, 'cmd-schema-1')",
            rusqlite::params![&books.person_id, STAMP, PRAKARI_ACTOR],
        )
        .unwrap();

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE messaging_consent SET status = 'revoked' WHERE id = 'mc-1'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(update_err.contains(CONSENT_IMMUTABLE), "{update_err}");

    let delete_err = books
        .db
        .conn()
        .execute("DELETE FROM messaging_consent WHERE id = 'mc-1'", [])
        .unwrap_err()
        .to_string();
    assert!(delete_err.contains(CONSENT_IMMUTABLE), "{delete_err}");
}

#[test]
fn set_person_details_sex_and_record_person_deceased_validate_audit_and_replay() {
    let books = books();
    let guarantor_id = patients::create_person(
        &books.db,
        &request("guarantor", "guarantor"),
        &NewPerson {
            first_name: "Nora",
            last_name: "Hale",
            birth_date: Some(date("1980-03-15")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();

    for (idx, (sex, code)) in [
        (Sex::Female, "female"),
        (Sex::Male, "male"),
        (Sex::Other, "other"),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("sex-{idx}");
        let result = patients::set_person_details(
            &books.db,
            &request(&key, &key),
            &PersonDetails {
                patient_id: &books.patient_id,
                preferred_name: None,
                sex: Some(sex),
                language: None,
                interpreter_needed: false,
            },
        )
        .unwrap();
        assert_eq!(result, books.person_id);
        let stored: Option<String> = books
            .db
            .conn()
            .query_row(
                "SELECT sex FROM person WHERE id = ?1",
                [&books.person_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored.as_deref(), Some(code));
    }

    let before_replay_audits = audit_count_for(&books, "set_person_details", "success");
    let replayed = patients::set_person_details(
        &books.db,
        &request("sex-0", "sex-0"),
        &PersonDetails {
            patient_id: &books.patient_id,
            preferred_name: None,
            sex: Some(Sex::Female),
            language: None,
            interpreter_needed: false,
        },
    )
    .unwrap();
    assert_eq!(replayed, books.person_id);
    assert_eq!(
        audit_count_for(&books, "set_person_details", "success"),
        before_replay_audits
    );
    assert!(matches!(
        patients::set_person_details(
            &books.db,
            &request("sex-0", "different-hash"),
            &PersonDetails {
                patient_id: &books.patient_id,
                preferred_name: None,
                sex: Some(Sex::Male),
                language: None,
                interpreter_needed: false,
            },
        ),
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    patients::set_person_details(
        &books.db,
        &request("sex-clear", "sex-clear"),
        &PersonDetails {
            patient_id: &books.patient_id,
            preferred_name: None,
            sex: None,
            language: None,
            interpreter_needed: false,
        },
    )
    .unwrap();
    let cleared: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT sex FROM person WHERE id = ?1",
            [&books.person_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cleared, None);
    assert_eq!(
        last_audit_outcome(&books, PRAKARI_ACTOR),
        (
            "set_person_details".into(),
            "success".into(),
            None,
            Some(books.patient_id.clone())
        )
    );

    assert!(matches!(
        patients::record_person_deceased(
            &books.db,
            &request("dec-before", "dec-before"),
            &guarantor_id,
            date("1980-03-14"),
        ),
        Err(CommandError::Person(PersonError::DeceasedBeforeBirthDate))
    ));
    let still_alive: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT deceased_on FROM person WHERE id = ?1",
            [&guarantor_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(still_alive, None);

    patients::record_person_deceased(
        &books.db,
        &request("dec-same-day", "dec-same-day"),
        &guarantor_id,
        date("1980-03-15"),
    )
    .unwrap();
    let stored_deceased: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT deceased_on FROM person WHERE id = ?1",
            [&guarantor_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_deceased.as_deref(), Some("1980-03-15"));

    let before_dec_replay = audit_count_for(&books, "record_person_deceased", "success");
    patients::record_person_deceased(
        &books.db,
        &request("dec-same-day", "dec-same-day"),
        &guarantor_id,
        date("1980-03-15"),
    )
    .unwrap();
    assert_eq!(
        audit_count_for(&books, "record_person_deceased", "success"),
        before_dec_replay
    );

    assert!(matches!(
        patients::record_person_deceased(
            &books.db,
            &request("dec-unknown", "dec-unknown"),
            "01JA0000000000000000009999",
            date("2026-11-01"),
        ),
        Err(CommandError::Person(PersonError::UnknownPerson))
    ));
    execute(
        &books.db,
        "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
        [&guarantor_id],
    );
    assert!(matches!(
        patients::record_person_deceased(
            &books.db,
            &request("dec-inactive", "dec-inactive"),
            &guarantor_id,
            date("2026-11-01"),
        ),
        Err(CommandError::Person(PersonError::PersonNotActive))
    ));
}

#[test]
fn contact_points_support_kinds_uses_ranks_effective_intervals_and_scoping() {
    let books = books();
    let (_, other_person_id) = new_patient(&books.db, "other-cp", "Sam", "Vale");
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let other_id = patients::add_contact_point(
        &books.db,
        &request("cp-other", "cp-other"),
        &NewContactPoint {
            person_id: &other_person_id,
            kind: ContactKind::Phone,
            value: "555-999-0000",
            use_kind: ContactUse::Home,
            rank: 1,
            effective_from: date("2026-01-01"),
            effective_to: None,
        },
    )
    .unwrap();
    assert!(!other_id.is_empty());

    let phone_id = patients::add_contact_point(
        &books.db,
        &request("cp-phone", "cp-phone"),
        &NewContactPoint {
            person_id: &books.person_id,
            kind: ContactKind::Phone,
            value: "  303-555-0142  ",
            use_kind: ContactUse::Mobile,
            rank: 2,
            effective_from: date("2026-01-10"),
            effective_to: None,
        },
    )
    .unwrap();
    let email_id = patients::add_contact_point(
        &books.db,
        &request("cp-email", "cp-email"),
        &NewContactPoint {
            person_id: &books.person_id,
            kind: ContactKind::Email,
            value: "ada@example.test",
            use_kind: ContactUse::Work,
            rank: 1,
            effective_from: date("2026-01-05"),
            effective_to: None,
        },
    )
    .unwrap();
    let address_id = patients::add_contact_point(
        &books.db,
        &request("cp-addr", "cp-addr"),
        &NewContactPoint {
            person_id: &books.person_id,
            kind: ContactKind::Address,
            value: "742 Evergreen Terrace, Denver, CO 80202",
            use_kind: ContactUse::Home,
            rank: 1,
            effective_from: date("2026-02-01"),
            effective_to: Some(date("2026-12-31")),
        },
    )
    .unwrap();

    assert!(matches!(
        patients::add_contact_point(
            &books.db,
            &request("cp-empty", "cp-empty"),
            &NewContactPoint {
                person_id: &books.person_id,
                kind: ContactKind::Email,
                value: "   ",
                use_kind: ContactUse::Home,
                rank: 1,
                effective_from: date("2026-01-01"),
                effective_to: None,
            },
        ),
        Err(CommandError::Person(PersonError::ContactPointValueEmpty))
    ));
    assert!(matches!(
        patients::add_contact_point(
            &books.db,
            &request("cp-rank0", "cp-rank0"),
            &NewContactPoint {
                person_id: &books.person_id,
                kind: ContactKind::Email,
                value: "a@b.test",
                use_kind: ContactUse::Home,
                rank: 0,
                effective_from: date("2026-01-01"),
                effective_to: None,
            },
        ),
        Err(CommandError::Person(PersonError::ContactPointRankInvalid))
    ));
    assert!(matches!(
        patients::add_contact_point(
            &books.db,
            &request("cp-bad-range", "cp-bad-range"),
            &NewContactPoint {
                person_id: &books.person_id,
                kind: ContactKind::Email,
                value: "a@b.test",
                use_kind: ContactUse::Home,
                rank: 1,
                effective_from: date("2026-06-10"),
                effective_to: Some(date("2026-06-09")),
            },
        ),
        Err(CommandError::Person(
            PersonError::ContactPointEffectiveRangeInvalid
        ))
    ));

    assert!(matches!(
        patients::end_contact_point(
            &books.db,
            &request("cp-end-early", "cp-end-early"),
            &phone_id,
            date("2026-01-09"),
        ),
        Err(CommandError::Person(
            PersonError::ContactPointEffectiveRangeInvalid
        ))
    ));
    patients::end_contact_point(
        &books.db,
        &request("cp-end-ok", "cp-end-ok"),
        &phone_id,
        date("2026-01-10"),
    )
    .unwrap();
    assert!(matches!(
        patients::end_contact_point(
            &books.db,
            &request("cp-end-again", "cp-end-again"),
            &phone_id,
            date("2026-02-01"),
        ),
        Err(CommandError::Person(PersonError::ContactPointAlreadyEnded))
    ));
    assert!(matches!(
        patients::end_contact_point(
            &books.db,
            &request("cp-end-missing", "cp-end-missing"),
            "01JA0000000000000000009999",
            date("2026-02-01"),
        ),
        Err(CommandError::Person(PersonError::UnknownContactPoint))
    ));

    let points = patients::person_contact_points(&books.db, &reader, &books.person_id).unwrap();
    assert_eq!(points.len(), 3);
    assert_eq!(points[0].id, email_id);
    assert_eq!(points[0].kind, ContactKind::Email);
    assert_eq!(points[0].use_kind, ContactUse::Work);
    assert_eq!(points[0].rank, 1);
    assert_eq!(points[1].id, address_id);
    assert_eq!(points[1].kind, ContactKind::Address);
    assert_eq!(points[1].effective_to, Some(date("2026-12-31")));
    assert_eq!(points[2].id, phone_id);
    assert_eq!(points[2].value, "303-555-0142");
    assert_eq!(points[2].use_kind, ContactUse::Mobile);
    assert_eq!(points[2].effective_to, Some(date("2026-01-10")));

    assert_eq!(
        last_audit_outcome(&books, PRAKARI_ACTOR),
        (
            "person_contact_points".into(),
            "success".into(),
            None,
            Some(books.patient_id.clone())
        )
    );
    assert!(
        patients::person_contact_points(&books.db, &reader, "01JA0000000000000000009999")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn reminder_to_person_with_no_consent_for_channel_and_purpose_is_not_queued() {
    let books = books();

    assert!(matches!(
        messaging::check_message_allowed(
            &books.db,
            &books.person_id,
            MessagingChannel::Sms,
            MessagingPurpose::AppointmentReminders,
        ),
        Err(MessagingError::NoConsent {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
        })
    ));

    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("msg-no-consent", "msg-no-consent"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "Reminder: visit tomorrow at 9 AM.",
            },
        ),
        Err(CommandError::Messaging(MessagingError::NoConsent {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
        }))
    ));
    assert_eq!(outbox_count(&books), 0);
    assert_eq!(
        audit_count_for(&books, "queue_patient_message", "failed"),
        1
    );

    messaging::record_messaging_consent(
        &books.db,
        &request("consent-email-rem", "consent-email-rem"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    messaging::record_messaging_consent(
        &books.db,
        &request("consent-sms-recall", "consent-sms-recall"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::Recall,
            status: ConsentStatus::Granted,
            source: ConsentSource::VerbalFrontDesk,
        },
    )
    .unwrap();

    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("msg-still-no-sms-rem", "msg-still-no-sms-rem"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "Reminder: visit tomorrow at 9 AM.",
            },
        ),
        Err(CommandError::Messaging(MessagingError::NoConsent {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
        }))
    ));
    assert_eq!(outbox_count(&books), 0);
}

#[test]
fn granting_consent_allows_queueing_and_revocation_blocks_new_messages_while_retaining_history() {
    let mut books = books();
    insert_user(&books.db, SECOND_STAFF, "Taylor Desk");
    assign_template(&books.db, SECOND_STAFF, "fd", None);
    let (_, other_person_id) = new_patient(&books.db, "other-mc", "Mia", "Chen");

    let t1_dt = Denver
        .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    let t2_dt = t1_dt + Duration::hours(2);
    let t1 = t1_dt.naive_utc();
    let t2 = t2_dt.naive_utc();
    books.db.set_clock(Clock::Fixed(t1_dt));

    messaging::record_messaging_consent(
        &books.db,
        &request("other-grant", "other-grant"),
        &NewMessagingConsent {
            person_id: &other_person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();

    let granted_id = messaging::record_messaging_consent(
        &books.db,
        &request("grant-sms-rem", "grant-sms-rem"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::VerbalFrontDesk,
        },
    )
    .unwrap();

    messaging::check_message_allowed(
        &books.db,
        &books.person_id,
        MessagingChannel::Sms,
        MessagingPurpose::AppointmentReminders,
    )
    .unwrap();
    let outbox_id = messaging::queue_patient_message(
        &books.db,
        &request("queue-1", "queue-1"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder: visit tomorrow at 9 AM.",
        },
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 1);
    let (destination, kind, payload, state): (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT destination, kind, payload, delivery_state FROM outbox_message WHERE id = ?1",
            [&outbox_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(destination, "patient_messaging");
    assert_eq!(kind, "sms:appointment_reminders");
    assert_eq!(payload, "Reminder: visit tomorrow at 9 AM.");
    assert_eq!(state, "pending");

    books.db.set_clock(Clock::Fixed(t2_dt));
    let revoked_id = messaging::record_messaging_consent(
        &books.db,
        &as_user(SECOND_STAFF, "revoke-sms-rem"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Revoked,
            source: ConsentSource::SmsReply,
        },
    )
    .unwrap();

    assert!(matches!(
        messaging::check_message_allowed(
            &books.db,
            &books.person_id,
            MessagingChannel::Sms,
            MessagingPurpose::AppointmentReminders,
        ),
        Err(MessagingError::ConsentRevoked {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            revoked_at,
        }) if revoked_at == t2
    ));
    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("queue-2", "queue-2"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "Second reminder should not queue.",
            },
        ),
        Err(CommandError::Messaging(MessagingError::ConsentRevoked {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            revoked_at,
        })) if revoked_at == t2
    ));
    assert_eq!(outbox_count(&books), 1);

    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let history =
        messaging::person_messaging_consent_history(&books.db, &reader, &books.person_id).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].id, granted_id);
    assert_eq!(history[0].status, ConsentStatus::Granted);
    assert_eq!(history[0].source, ConsentSource::VerbalFrontDesk);
    assert_eq!(history[0].recorded_at, t1);
    assert_eq!(history[0].recorded_by_user_id, PRAKARI_ACTOR);
    assert_eq!(history[1].id, revoked_id);
    assert_eq!(history[1].status, ConsentStatus::Revoked);
    assert_eq!(history[1].source, ConsentSource::SmsReply);
    assert_eq!(history[1].recorded_at, t2);
    assert_eq!(history[1].recorded_by_user_id, SECOND_STAFF);
    assert!(history[1].position > history[0].position);

    let current =
        messaging::current_messaging_consent(&books.db, &reader, &books.person_id).unwrap();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].id, revoked_id);
    assert_eq!(current[0].status, ConsentStatus::Revoked);

    let regranted_id = messaging::record_messaging_consent(
        &books.db,
        &request("regrant-same-instant", "regrant-same-instant"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    let current_after_regrant =
        messaging::current_messaging_consent(&books.db, &reader, &books.person_id).unwrap();
    assert_eq!(current_after_regrant.len(), 1);
    assert_eq!(current_after_regrant[0].id, regranted_id);
    assert_eq!(current_after_regrant[0].status, ConsentStatus::Granted);
    assert_eq!(current_after_regrant[0].recorded_at, t2);
    messaging::queue_patient_message(
        &books.db,
        &request("queue-3", "queue-3"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder after re-opt-in.",
        },
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 2);
}

#[test]
fn deceased_person_gets_no_recall_and_no_reminder_even_with_prior_consent() {
    let mut books = books();
    let now = Denver
        .with_ymd_and_hms(2026, 11, 3, 15, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    books.db.set_clock(Clock::Fixed(now));
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let (deceased_patient_id, deceased_person_id) =
        seed_due_recall_patient(&books, "dec", "Evelyn", "Mercer");
    let (living_patient_id, living_person_id) =
        seed_due_recall_patient(&books, "liv", "Clara", "Benton");

    setup_booking_schedule(&books);
    let deceased_appt = book_unconfirmed_visit(
        &books,
        "visit-dec",
        &deceased_patient_id,
        "2026-11-04T09:00:00",
        "2026-11-04T09:30:00",
    );
    let living_appt = book_unconfirmed_visit(
        &books,
        "visit-liv",
        &living_patient_id,
        "2026-11-04T10:00:00",
        "2026-11-04T10:30:00",
    );

    for (idx, purpose) in [
        MessagingPurpose::AppointmentReminders,
        MessagingPurpose::Recall,
        MessagingPurpose::Marketing,
    ]
    .into_iter()
    .enumerate()
    {
        for (tag, person_id) in [("dec", &deceased_person_id), ("liv", &living_person_id)] {
            let key = format!("grant-{tag}-{idx}");
            messaging::record_messaging_consent(
                &books.db,
                &request(&key, &key),
                &NewMessagingConsent {
                    person_id,
                    channel: MessagingChannel::Sms,
                    purpose,
                    status: ConsentStatus::Granted,
                    source: ConsentSource::VerbalFrontDesk,
                },
            )
            .unwrap();
        }
    }

    assert!(
        lists::due_recall(&books.db, &reader)
            .unwrap()
            .iter()
            .any(|row| row.patient_id == deceased_patient_id)
    );
    assert!(
        communication::appointment_reminder_target(&books.db, &reader, &deceased_appt)
            .unwrap()
            .is_some()
    );
    let unconfirmed_before =
        catalog::run_report(&books.db, &reader, "unconfirmed", &ReportRequest::default()).unwrap();
    assert_eq!(unconfirmed_before.rows.len(), 2);

    let deceased_on = date("2026-11-03");
    patients::record_person_deceased(
        &books.db,
        &request("mark-deceased", "mark-deceased"),
        &deceased_person_id,
        deceased_on,
    )
    .unwrap();

    for purpose in [
        MessagingPurpose::AppointmentReminders,
        MessagingPurpose::Recall,
        MessagingPurpose::Marketing,
    ] {
        assert!(matches!(
            messaging::check_message_allowed(
                &books.db,
                &deceased_person_id,
                MessagingChannel::Sms,
                purpose,
            ),
            Err(MessagingError::PersonDeceased { deceased_on: d }) if d == deceased_on
        ));
    }
    assert!(matches!(
        messaging::check_message_allowed(
            &books.db,
            &deceased_person_id,
            MessagingChannel::Phone,
            MessagingPurpose::AppointmentReminders,
        ),
        Err(MessagingError::PersonDeceased { deceased_on: d }) if d == deceased_on
    ));

    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("queue-dec-rem", "queue-dec-rem"),
            &NewPatientMessage {
                person_id: &deceased_person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "Must never queue.",
            },
        ),
        Err(CommandError::Messaging(MessagingError::PersonDeceased {
            deceased_on: d,
        })) if d == deceased_on
    ));
    assert_eq!(outbox_count(&books), 0);

    let due_after = lists::due_recall(&books.db, &reader).unwrap();
    assert!(
        !due_after
            .iter()
            .any(|row| row.patient_id == deceased_patient_id)
    );
    assert!(
        due_after
            .iter()
            .any(|row| row.patient_id == living_patient_id)
    );

    let unbooked_after = lists::due_recall_unbooked(&books.db, &reader).unwrap();
    assert!(
        !unbooked_after
            .iter()
            .any(|row| row.patient_id == deceased_patient_id)
    );

    let campaign_after =
        communication::marketing_campaign_recipients(&books.db, &reader, None).unwrap();
    assert!(
        !campaign_after
            .iter()
            .any(|row| row.patient_id == deceased_patient_id)
    );
    assert!(
        campaign_after
            .iter()
            .any(|row| row.patient_id == living_patient_id)
    );

    assert!(
        communication::appointment_reminder_target(&books.db, &reader, &deceased_appt)
            .unwrap()
            .is_none()
    );
    assert!(
        communication::appointment_reminder_target(&books.db, &reader, &living_appt)
            .unwrap()
            .is_some()
    );

    assert!(matches!(
        communication::send_marketing_message(
            &books.db,
            &request("mkt-dec", "mkt-dec"),
            &deceased_patient_id,
            CommunicationChannel::Text,
        ),
        Err(CommandError::Person(PersonError::PersonDeceased {
            deceased_on: d,
        })) if d == deceased_on
    ));
    assert!(matches!(
        outreach::record_recall_contact(
            &books.db,
            &request("recall-contact-dec", "recall-contact-dec"),
            &deceased_patient_id,
            ContactPurpose::Recall,
            ContactOutcome::LeftMessage,
        ),
        Err(CommandError::Person(PersonError::PersonDeceased {
            deceased_on: d,
        })) if d == deceased_on
    ));

    let unconfirmed_after =
        catalog::run_report(&books.db, &reader, "unconfirmed", &ReportRequest::default()).unwrap();
    assert_eq!(unconfirmed_after.rows.len(), 1);
    assert_eq!(
        unconfirmed_after.rows[0].patient_id.as_deref(),
        Some(living_patient_id.as_str())
    );

    let (inactive_dec_patient, inactive_dec_person) =
        new_patient(&books.db, "inact-dec", "Arthur", "Pendleton");
    let (inactive_liv_patient, _) = new_patient(&books.db, "inact-liv", "Beatrice", "Holloway");
    for (appt_id, patient_id) in [
        ("01JA0000000000000000000880", &inactive_dec_patient),
        ("01JA0000000000000000000881", &inactive_liv_patient),
    ] {
        let chart_id: String = books
            .db
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                [patient_id],
                |row| row.get(0),
            )
            .unwrap();
        execute(
            &books.db,
            "INSERT INTO appointment \
             (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, start_utc_offset, end_utc_offset, status) \
             VALUES (?1, ?2, ?3, '2025-01-10T09:00:00', '2025-01-10T09:30:00', 'America/Denver', '2026a', '-07:00', '-07:00', 'completed')",
            rusqlite::params![appt_id, chart_id, PRAKARI_OFFICE],
        );
    }
    patients::record_person_deceased(
        &books.db,
        &request("mark-inact-dec", "mark-inact-dec"),
        &inactive_dec_person,
        deceased_on,
    )
    .unwrap();
    let reactivation = catalog::run_report(
        &books.db,
        &reader,
        "reactivation",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(
        !reactivation
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(inactive_dec_patient.as_str()))
    );
    assert!(
        reactivation
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(inactive_liv_patient.as_str()))
    );
}

#[test]
fn queue_patient_message_respects_communication_preference_marketing_opt_out_and_outreach_stop() {
    let mut books = books();
    let now = Denver
        .with_ymd_and_hms(2026, 11, 3, 12, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    books.db.set_clock(Clock::Fixed(now));

    for (key, channel, purpose) in [
        ("c1", MessagingChannel::Sms, MessagingPurpose::Marketing),
        (
            "c2",
            MessagingChannel::Sms,
            MessagingPurpose::AppointmentReminders,
        ),
        ("c3", MessagingChannel::Sms, MessagingPurpose::Recall),
        (
            "c4",
            MessagingChannel::Email,
            MessagingPurpose::AppointmentReminders,
        ),
    ] {
        messaging::record_messaging_consent(
            &books.db,
            &request(key, key),
            &NewMessagingConsent {
                person_id: &books.person_id,
                channel,
                purpose,
                status: ConsentStatus::Granted,
                source: ConsentSource::WebForm,
            },
        )
        .unwrap();
    }

    communication::set_marketing_opt_out(
        &books.db,
        &request("opt-out", "opt-out"),
        &books.patient_id,
        true,
    )
    .unwrap();
    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("mkt-blocked", "mkt-blocked"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::Marketing,
                payload: "Autumn whitening offer.",
            },
        ),
        Err(CommandError::Messaging(MessagingError::MarketingOptedOut {
            opted_out_on,
        })) if opted_out_on == date("2026-11-03")
    ));
    assert_eq!(outbox_count(&books), 0);

    messaging::queue_patient_message(
        &books.db,
        &request("rem-still-ok", "rem-still-ok"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder: checkup tomorrow.",
        },
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 1);

    communication::set_communication_preference(
        &books.db,
        &request("pref-email", "pref-email"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Email,
            allow_voicemail: true,
        },
    )
    .unwrap();
    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("sms-blocked-by-pref", "sms-blocked-by-pref"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "SMS blocked by email preference.",
            },
        ),
        Err(CommandError::Messaging(
            MessagingError::ChannelNotPermitted {
                preferred: CommunicationChannel::Email,
            }
        ))
    ));
    messaging::queue_patient_message(
        &books.db,
        &request("email-allowed", "email-allowed"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Email reminder allowed.",
        },
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 2);

    outreach::set_outreach_stop(
        &books.db,
        &request("stop-declined", "stop-declined"),
        &books.patient_id,
        Some(OutreachReason::DeclinedRecall),
    )
    .unwrap();
    assert!(matches!(
        messaging::check_message_allowed(
            &books.db,
            &books.person_id,
            MessagingChannel::Sms,
            MessagingPurpose::Recall,
        ),
        Err(MessagingError::OutreachStopped {
            reason: OutreachReason::DeclinedRecall,
        })
    ));
    messaging::check_message_allowed(
        &books.db,
        &books.person_id,
        MessagingChannel::Email,
        MessagingPurpose::AppointmentReminders,
    )
    .unwrap();

    outreach::set_outreach_stop(
        &books.db,
        &request("stop-dnc", "stop-dnc"),
        &books.patient_id,
        Some(OutreachReason::DoNotContact),
    )
    .unwrap();
    assert!(matches!(
        messaging::check_message_allowed(
            &books.db,
            &books.person_id,
            MessagingChannel::Email,
            MessagingPurpose::AppointmentReminders,
        ),
        Err(MessagingError::OutreachStopped {
            reason: OutreachReason::DoNotContact,
        })
    ));

    outreach::set_outreach_stop(
        &books.db,
        &request("resume-stop", "resume-stop"),
        &books.patient_id,
        None,
    )
    .unwrap();
    assert!(matches!(
        messaging::queue_patient_message(
            &books.db,
            &request("blank-payload", "blank-payload"),
            &NewPatientMessage {
                person_id: &books.person_id,
                channel: MessagingChannel::Email,
                purpose: MessagingPurpose::AppointmentReminders,
                payload: "   ",
            },
        ),
        Err(CommandError::Messaging(MessagingError::EmptyPayload))
    ));
    assert_eq!(outbox_count(&books), 2);
}

#[test]
fn person_contact_and_consent_commands_and_reads_enforce_permissions_without_existence_leaks() {
    let books = books();
    insert_user(&books.db, VIEW_ONLY, "View Only");
    insert_user(&books.db, EDIT_ONLY, "Edit Only");
    create_role(
        &books.db,
        "view-only-role",
        "View Only",
        &[Permission::PatientView],
    );
    create_role(
        &books.db,
        "edit-only-role",
        "Edit Only",
        &[Permission::PatientEdit],
    );
    assign_role(&books.db, VIEW_ONLY, "view-only-role", None);
    assign_role(&books.db, EDIT_ONLY, "edit-only-role", None);

    let cp_id = patients::add_contact_point(
        &books.db,
        &request("seed-cp", "seed-cp"),
        &NewContactPoint {
            person_id: &books.person_id,
            kind: ContactKind::Phone,
            value: "555-0100",
            use_kind: ContactUse::Mobile,
            rank: 1,
            effective_from: date("2026-01-01"),
            effective_to: None,
        },
    )
    .unwrap();

    for (tag, id, patient_target, expected_patient) in [
        (
            "real",
            books.person_id.as_str(),
            books.patient_id.as_str(),
            Some(books.patient_id.clone()),
        ),
        (
            "unknown",
            "01JA0000000000000000009999",
            "01JA0000000000000000009999",
            None,
        ),
        ("malformed", "not-a-ulid", "not-a-ulid", None),
    ] {
        assert!(matches!(
            patients::set_person_details(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-sex-{tag}")),
                &PersonDetails {
                    patient_id: patient_target,
                    preferred_name: None,
                    sex: Some(Sex::Female),
                    language: None,
                    interpreter_needed: false,
                },
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "set_person_details".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            patients::record_person_deceased(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-dec-{tag}")),
                id,
                date("2026-11-01"),
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "record_person_deceased".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            patients::add_contact_point(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-add-cp-{tag}")),
                &NewContactPoint {
                    person_id: id,
                    kind: ContactKind::Email,
                    value: "x@y.test",
                    use_kind: ContactUse::Home,
                    rank: 1,
                    effective_from: date("2026-01-01"),
                    effective_to: None,
                },
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "add_contact_point".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            messaging::record_messaging_consent(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-mc-{tag}")),
                &NewMessagingConsent {
                    person_id: id,
                    channel: MessagingChannel::Sms,
                    purpose: MessagingPurpose::Recall,
                    status: ConsentStatus::Granted,
                    source: ConsentSource::VerbalFrontDesk,
                },
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "record_messaging_consent".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            messaging::queue_patient_message(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-q-{tag}")),
                &NewPatientMessage {
                    person_id: id,
                    channel: MessagingChannel::Sms,
                    purpose: MessagingPurpose::Recall,
                    payload: "Hello",
                },
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "queue_patient_message".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient.clone()
            )
        );

        let no_view = Reader { user_id: EDIT_ONLY };
        assert!(matches!(
            patients::person_contact_points(&books.db, &no_view, id),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, EDIT_ONLY),
            (
                "person_contact_points".into(),
                "denied".into(),
                Some("patient.view".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            messaging::person_messaging_consent_history(&books.db, &no_view, id),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, EDIT_ONLY),
            (
                "person_messaging_consent_history".into(),
                "denied".into(),
                Some("patient.view".into()),
                expected_patient.clone()
            )
        );

        assert!(matches!(
            messaging::current_messaging_consent(&books.db, &no_view, id),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, EDIT_ONLY),
            (
                "current_messaging_consent".into(),
                "denied".into(),
                Some("patient.view".into()),
                expected_patient
            )
        );
    }

    for (tag, target_cp, expected_patient) in [
        ("real", cp_id.as_str(), Some(books.patient_id.clone())),
        ("unknown", "01JA0000000000000000009999", None),
        ("malformed", "not-a-ulid", None),
    ] {
        assert!(matches!(
            patients::end_contact_point(
                &books.db,
                &as_user(VIEW_ONLY, &format!("deny-end-cp-{tag}")),
                target_cp,
                date("2026-06-01"),
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        assert_eq!(
            last_audit_outcome(&books, VIEW_ONLY),
            (
                "end_contact_point".into(),
                "denied".into(),
                Some("patient.edit".into()),
                expected_patient
            )
        );
    }
}

#[test]
fn marketing_send_and_campaign_recipients_enforce_messaging_consent_opt_in_and_revocation() {
    let mut books = books();
    let now = Denver
        .with_ymd_and_hms(2026, 11, 3, 14, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    books.db.set_clock(Clock::Fixed(now));
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let (target_patient, target_person) =
        seed_due_recall_patient(&books, "mkt-tgt", "Iris", "Solis");
    let (control_patient, _) = seed_due_recall_patient(&books, "mkt-ctl", "Jude", "Keller");

    assert!(matches!(
        communication::send_marketing_message(
            &books.db,
            &request("mkt-no-consent", "mkt-no-consent"),
            &target_patient,
            CommunicationChannel::Text,
        ),
        Err(CommandError::Messaging(MessagingError::NoConsent {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::Marketing,
        }))
    ));

    messaging::record_messaging_consent(
        &books.db,
        &request("grant-sms-mkt", "grant-sms-mkt"),
        &NewMessagingConsent {
            person_id: &target_person,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::Marketing,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();

    communication::send_marketing_message(
        &books.db,
        &request("mkt-sms-ok", "mkt-sms-ok"),
        &target_patient,
        CommunicationChannel::Text,
    )
    .unwrap();
    assert!(matches!(
        communication::send_marketing_message(
            &books.db,
            &request("mkt-email-still-none", "mkt-email-still-none"),
            &target_patient,
            CommunicationChannel::Email,
        ),
        Err(CommandError::Messaging(MessagingError::NoConsent {
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::Marketing,
        }))
    ));

    assert!(
        communication::marketing_campaign_recipients(
            &books.db,
            &reader,
            Some(CommunicationChannel::Text),
        )
        .unwrap()
        .iter()
        .any(|row| row.patient_id == target_patient)
    );

    communication::set_marketing_opt_out(
        &books.db,
        &request("legacy-opt-in", "legacy-opt-in"),
        &target_patient,
        false,
    )
    .unwrap();
    messaging::record_messaging_consent(
        &books.db,
        &request("revoke-sms-mkt", "revoke-sms-mkt"),
        &NewMessagingConsent {
            person_id: &target_person,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::Marketing,
            status: ConsentStatus::Revoked,
            source: ConsentSource::SmsReply,
        },
    )
    .unwrap();

    assert!(matches!(
        communication::send_marketing_message(
            &books.db,
            &request("mkt-sms-revoked", "mkt-sms-revoked"),
            &target_patient,
            CommunicationChannel::Text,
        ),
        Err(CommandError::Messaging(MessagingError::ConsentRevoked {
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::Marketing,
            ..
        }))
    ));

    let text_recipients = communication::marketing_campaign_recipients(
        &books.db,
        &reader,
        Some(CommunicationChannel::Text),
    )
    .unwrap();
    assert!(
        !text_recipients
            .iter()
            .any(|row| row.patient_id == target_patient)
    );
    assert!(
        text_recipients
            .iter()
            .any(|row| row.patient_id == control_patient)
    );

    let any_recipients =
        communication::marketing_campaign_recipients(&books.db, &reader, None).unwrap();
    assert!(
        !any_recipients
            .iter()
            .any(|row| row.patient_id == target_patient)
    );
    assert!(
        any_recipients
            .iter()
            .any(|row| row.patient_id == control_patient)
    );

    messaging::record_messaging_consent(
        &books.db,
        &request("grant-email-mkt", "grant-email-mkt"),
        &NewMessagingConsent {
            person_id: &target_person,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::Marketing,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    let text_after_email = communication::marketing_campaign_recipients(
        &books.db,
        &reader,
        Some(CommunicationChannel::Text),
    )
    .unwrap();
    assert!(
        !text_after_email
            .iter()
            .any(|row| row.patient_id == target_patient)
    );
    let email_after_grant = communication::marketing_campaign_recipients(
        &books.db,
        &reader,
        Some(CommunicationChannel::Email),
    )
    .unwrap();
    assert!(
        email_after_grant
            .iter()
            .any(|row| row.patient_id == target_patient)
    );
}

#[test]
fn waitlist_offers_and_deposit_confirmations_enforce_consent_and_deceased_exclusion() {
    let mut books = books();
    let now = Denver
        .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    books.db.set_clock(Clock::Fixed(now));
    setup_booking_schedule(&books);
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let (holder_patient, _) = new_patient(&books.db, "wl-holder", "Holder", "Patient");
    let (deceased_patient, deceased_person) =
        new_patient(&books.db, "wl-dec", "Deceased", "Waiter");
    let (no_consent_patient, _) = new_patient(&books.db, "wl-none", "NoConsent", "Waiter");
    let (revoked_patient, revoked_person) = new_patient(&books.db, "wl-rev", "Revoked", "Waiter");
    let (later_deceased_patient, later_deceased_person) =
        new_patient(&books.db, "wl-later-dec", "LaterDead", "Waiter");
    let (consented_patient, consented_person) =
        new_patient(&books.db, "wl-ok", "Consented", "Waiter");

    for (tag, person_id) in [
        ("dec", &deceased_person),
        ("rev", &revoked_person),
        ("later", &later_deceased_person),
        ("ok", &consented_person),
    ] {
        let key = format!("wl-grant-{tag}");
        messaging::record_messaging_consent(
            &books.db,
            &request(&key, &key),
            &NewMessagingConsent {
                person_id,
                channel: MessagingChannel::Sms,
                purpose: MessagingPurpose::AppointmentReminders,
                status: ConsentStatus::Granted,
                source: ConsentSource::VerbalFrontDesk,
            },
        )
        .unwrap();
    }
    messaging::record_messaging_consent(
        &books.db,
        &request("wl-revoke-rev", "wl-revoke-rev"),
        &NewMessagingConsent {
            person_id: &revoked_person,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Revoked,
            source: ConsentSource::SmsReply,
        },
    )
    .unwrap();
    patients::record_person_deceased(
        &books.db,
        &request("wl-mark-dec", "wl-mark-dec"),
        &deceased_person,
        date("2026-11-03"),
    )
    .unwrap();

    for (key, patient_id, priority) in [
        ("e-dec", &deceased_patient, WaitlistPriority::Urgent),
        ("e-none", &no_consent_patient, WaitlistPriority::Urgent),
        ("e-rev", &revoked_patient, WaitlistPriority::Normal),
        ("e-later", &later_deceased_patient, WaitlistPriority::Normal),
        ("e-ok", &consented_patient, WaitlistPriority::Normal),
    ] {
        waitlist_policy::add_waitlist_entry(
            &books.db,
            &request(key, key),
            &NewWaitlistEntry {
                office_id: PRAKARI_OFFICE,
                patient_id,
                provider_id: Some(PRAKARI_PROVIDER),
                appointment_type_id: None,
                needed_minutes: 30,
                priority,
                notes: None,
            },
        )
        .unwrap();
    }

    let appt_id = book_unconfirmed_visit(
        &books,
        "wl-slot",
        &holder_patient,
        "2026-11-04T09:00:00",
        "2026-11-04T09:30:00",
    );
    schedule::cancel_appointment_for(
        &books.db,
        &request("wl-cancel", "wl-cancel"),
        &appt_id,
        CancelReason::ScheduleConflict,
    )
    .unwrap();

    let board = waitlist_policy::list_waitlist(&books.db, &reader, PRAKARI_OFFICE).unwrap();
    assert_eq!(board.offers.len(), 4);
    assert!(
        !board
            .offers
            .iter()
            .any(|offer| offer.patient_id == deceased_patient)
    );
    assert_eq!(board.offers[0].patient_id, no_consent_patient);
    assert_eq!(outbox_count(&books), 0);

    let after_first_decline = waitlist_policy::decline_waitlist_offer(
        &books.db,
        &request("wl-dec-1", "wl-dec-1"),
        &board.offers[0].id,
    )
    .unwrap();
    assert_eq!(
        after_first_decline.next_offer_id.as_deref(),
        Some(board.offers[1].id.as_str())
    );
    assert_eq!(outbox_count(&books), 0);

    patients::record_person_deceased(
        &books.db,
        &request("wl-mark-later-dec", "wl-mark-later-dec"),
        &later_deceased_person,
        date("2026-11-03"),
    )
    .unwrap();

    let after_second_decline = waitlist_policy::decline_waitlist_offer(
        &books.db,
        &request("wl-dec-2", "wl-dec-2"),
        &board.offers[1].id,
    )
    .unwrap();
    assert_eq!(
        after_second_decline.next_offer_id.as_deref(),
        Some(board.offers[3].id.as_str())
    );
    assert_eq!(outbox_count(&books), 1);

    waitlist_policy::set_practice_policies(
        &books.db,
        &request("pol-dep", "pol-dep"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 0,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 10000,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();

    let appt_no_consent = book_unconfirmed_visit(
        &books,
        "dep-none",
        &no_consent_patient,
        "2026-11-05T09:00:00",
        "2026-11-05T11:30:00",
    );
    waitlist_policy::collect_appointment_deposit(
        &books.db,
        &request("collect-none", "collect-none"),
        &appt_no_consent,
        10000,
        Tender::Card,
        None,
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 1);

    let appt_revoked = book_unconfirmed_visit(
        &books,
        "dep-rev",
        &revoked_patient,
        "2026-11-05T12:00:00",
        "2026-11-05T14:30:00",
    );
    waitlist_policy::collect_appointment_deposit(
        &books.db,
        &request("collect-rev", "collect-rev"),
        &appt_revoked,
        10000,
        Tender::Card,
        None,
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 1);

    let appt_deceased = book_unconfirmed_visit(
        &books,
        "dep-dec",
        &deceased_patient,
        "2026-11-05T15:00:00",
        "2026-11-05T17:30:00",
    );
    waitlist_policy::collect_appointment_deposit(
        &books.db,
        &request("collect-dec", "collect-dec"),
        &appt_deceased,
        10000,
        Tender::Card,
        None,
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 1);

    let appt_consented = book_unconfirmed_visit(
        &books,
        "dep-ok",
        &consented_patient,
        "2026-11-06T09:00:00",
        "2026-11-06T11:30:00",
    );
    waitlist_policy::collect_appointment_deposit(
        &books.db,
        &request("collect-ok", "collect-ok"),
        &appt_consented,
        10000,
        Tender::Card,
        None,
    )
    .unwrap();
    assert_eq!(outbox_count(&books), 2);
}

#[test]
fn deceased_person_is_excluded_from_schedule_calls_short_notice_and_unscheduled_treatment() {
    let mut books = books();
    let now = Denver
        .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
        .single()
        .unwrap()
        .fixed_offset();
    books.db.set_clock(Clock::Fixed(now));
    setup_booking_schedule(&books);
    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };

    let (deceased_patient, deceased_person) = new_patient(&books.db, "wl-dead", "Edna", "Vance");
    let (living_patient, _) = new_patient(&books.db, "wl-live", "Frank", "Vance");

    let deceased_closed_appt = book_unconfirmed_visit(
        &books,
        "closed-dead",
        &deceased_patient,
        "2026-11-04T09:00:00",
        "2026-11-04T09:30:00",
    );
    let living_closed_appt = book_unconfirmed_visit(
        &books,
        "closed-live",
        &living_patient,
        "2026-11-04T10:00:00",
        "2026-11-04T10:30:00",
    );
    closures::close_office_day(
        &books.db,
        &request("close-day", "close-day"),
        PRAKARI_OFFICE,
        date("2026-11-04"),
        "Weather closure",
    )
    .unwrap();

    execute(
        &books.db,
        "UPDATE appointment SET asap = 1 WHERE id IN (?1, ?2)",
        rusqlite::params![&deceased_closed_appt, &living_closed_appt],
    );

    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(120000));
    for (tag, patient_id) in [("dead", &deceased_patient), ("live", &living_patient)] {
        let chart_id: String = books
            .db
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                [patient_id],
                |row| row.get(0),
            )
            .unwrap();
        let save_key = format!("plan-{tag}");
        let saved = plans::save_plan_version(
            &books.db,
            &request(&save_key, &save_key),
            &PlanVersion {
                plan: PlanTarget::NewPlan {
                    chart_id: &chart_id,
                },
                label: "Crown plan",
                items: &[PlannedItem {
                    procedure_code_id: "code-crown",
                    phase: 1,
                    target: Some(whole_mouth()),
                    material: None,
                    alloy: None,
                }],
            },
        )
        .unwrap();
        let item_id: String = books
            .db
            .conn()
            .query_row(
                "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
                [&saved.version_id],
                |row| row.get(0),
            )
            .unwrap();
        let accept_key = format!("accept-{tag}");
        plans::accept_plan_item(
            &books.db,
            &request(&accept_key, &accept_key),
            &item_id,
            &ExpectedFigures::default(),
        )
        .unwrap();
    }

    patients::record_person_deceased(
        &books.db,
        &request("mark-worklist-dead", "mark-worklist-dead"),
        &deceased_person,
        date("2026-11-03"),
    )
    .unwrap();

    let schedule_calls = catalog::run_report(
        &books.db,
        &reader,
        "schedule_calls",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(
        !schedule_calls
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(deceased_patient.as_str()))
    );
    assert!(
        schedule_calls
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(living_patient.as_str()))
    );

    let preview =
        closures::closure_preview(&books.db, &reader, PRAKARI_OFFICE, date("2026-11-04")).unwrap();
    assert!(
        !preview
            .iter()
            .any(|visit| visit.patient_id == deceased_patient)
    );
    assert!(
        preview
            .iter()
            .any(|visit| visit.patient_id == living_patient)
    );

    let short = lists::short_notice(&books.db, &reader).unwrap();
    assert!(
        !short
            .iter()
            .any(|row| row.appointment_id == deceased_closed_appt)
    );
    assert!(
        short
            .iter()
            .any(|row| row.appointment_id == living_closed_appt)
    );

    let unscheduled = catalog::run_report(
        &books.db,
        &reader,
        "unscheduled_treatment",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(
        !unscheduled
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(deceased_patient.as_str()))
    );
    assert!(
        unscheduled
            .rows
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(living_patient.as_str()))
    );
}

struct RecordingTransport {
    sent: std::cell::RefCell<Vec<String>>,
}

impl RecordingTransport {
    fn new() -> Self {
        Self {
            sent: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn sent_ids(&self) -> Vec<String> {
        self.sent.borrow().clone()
    }
}

impl prakari::messaging::ClearinghouseTransport for RecordingTransport {
    fn send(
        &self,
        message: &prakari::messaging::OutboundMessage,
    ) -> Result<prakari::messaging::Acknowledgement, prakari::messaging::TransportError> {
        self.sent
            .borrow_mut()
            .push(message.outbox_message_id.clone());
        Ok(prakari::messaging::Acknowledgement {
            reference: format!("ACK-{}", message.outbox_message_id),
        })
    }
}

#[test]
fn outbound_messaging_pause_halts_patient_messages_while_clearinghouse_dispatches_and_resume_drains_pending()
 {
    let books = books();
    let actor = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let initial = messaging::outbound_messaging_status(&books.db, &actor).unwrap();
    assert!(!initial.paused);
    assert_eq!(initial.dedup_window_minutes, 60);
    assert_eq!(initial.pending_count, 0);

    messaging::record_messaging_consent(
        &books.db,
        &request("consent-sms-pause", "consent-sms-pause"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();

    let patient_outbox_id = messaging::queue_patient_message(
        &books.db,
        &request("queue-pause-1", "queue-pause-1"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder: cleaning tomorrow at 9 AM.",
        },
    )
    .unwrap();

    let paused = messaging::set_outbound_messaging_pause(
        &books.db,
        &request("pause-outbound", "pause-outbound"),
        true,
        Some("Carrier maintenance"),
        None,
    )
    .unwrap();
    assert!(paused.paused);
    assert_eq!(paused.reason.as_deref(), Some("Carrier maintenance"));
    assert_eq!(paused.paused_by.as_deref(), Some(PRAKARI_ACTOR));
    assert!(paused.paused_at.is_some());
    assert_eq!(paused.pending_count, 1);

    let transport = RecordingTransport::new();
    let paused_run = messaging::run_outbox_once(&books.db, &transport).unwrap();
    assert_eq!(paused_run.acknowledged, 0);
    assert_eq!(paused_run.failed, 0);
    assert_eq!(paused_run.skipped_paused, 1);
    assert!(transport.sent_ids().is_empty());

    let state_while_paused: String = books
        .db
        .conn()
        .query_row(
            "SELECT delivery_state FROM outbox_message WHERE id = ?1",
            [&patient_outbox_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state_while_paused, "pending");

    let resumed = messaging::set_outbound_messaging_pause(
        &books.db,
        &request("resume-outbound", "resume-outbound"),
        false,
        None,
        None,
    )
    .unwrap();
    assert!(!resumed.paused);
    assert!(resumed.reason.is_none());
    assert_eq!(resumed.pending_count, 1);

    let resumed_run = messaging::run_outbox_once(&books.db, &transport).unwrap();
    assert_eq!(resumed_run.acknowledged, 1);
    assert_eq!(resumed_run.skipped_paused, 0);
    assert_eq!(transport.sent_ids(), vec![patient_outbox_id.clone()]);

    let state_after_resume: String = books
        .db
        .conn()
        .query_row(
            "SELECT delivery_state FROM outbox_message WHERE id = ?1",
            [&patient_outbox_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state_after_resume, "sent");

    let after = messaging::outbound_messaging_status(&books.db, &actor).unwrap();
    assert_eq!(after.pending_count, 0);
}

#[test]
fn duplicate_send_window_suppresses_identical_and_keyed_messages_with_audit_and_allows_after_cooldown()
 {
    let mut books = books();
    messaging::record_messaging_consent(
        &books.db,
        &request("consent-dedup", "consent-dedup"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();

    let first_id = messaging::queue_patient_message(
        &books.db,
        &request("dedup-first", "dedup-first"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Confirming your Thursday visit at 10 AM.",
        },
    )
    .unwrap();

    let refused_before = audit_count_for(&books, "queue_patient_message", "failed");
    let duplicate = messaging::queue_patient_message(
        &books.db,
        &request("dedup-second-distinct-key", "dedup-second-distinct-key"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Confirming your Thursday visit at 10 AM.",
        },
    );
    assert!(matches!(
        duplicate,
        Err(CommandError::Messaging(
            MessagingError::DuplicateMessageSuppressed {
                ref existing_outbox_id,
                window_minutes: 60,
                ..
            }
        )) if existing_outbox_id == &first_id
    ));
    assert_eq!(
        audit_count_for(&books, "queue_patient_message", "failed"),
        refused_before + 1
    );

    let different_payload = messaging::queue_patient_message(
        &books.db,
        &request("dedup-different-payload", "dedup-different-payload"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Updated time: Thursday visit at 11 AM.",
        },
    )
    .unwrap();
    assert_ne!(different_payload, first_id);

    let keyed_first = messaging::queue_patient_message_with_dedup(
        &books.db,
        &request("dedup-keyed-1", "dedup-keyed-1"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder copy A",
        },
        Some("appt-123:24h"),
    )
    .unwrap();
    let keyed_dup = messaging::queue_patient_message_with_dedup(
        &books.db,
        &request("dedup-keyed-2", "dedup-keyed-2"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Reminder copy B with same dedup key",
        },
        Some("appt-123:24h"),
    );
    assert!(matches!(
        keyed_dup,
        Err(CommandError::Messaging(
            MessagingError::DuplicateMessageSuppressed {
                ref existing_outbox_id,
                ..
            }
        )) if existing_outbox_id == &keyed_first
    ));

    books.db.set_clock(Clock::Fixed(
        (books.db.now_utc() + Duration::minutes(61))
            .and_utc()
            .fixed_offset(),
    ));
    let after_window = messaging::queue_patient_message(
        &books.db,
        &request("dedup-after-window", "dedup-after-window"),
        &NewPatientMessage {
            person_id: &books.person_id,
            channel: MessagingChannel::Email,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: "Confirming your Thursday visit at 10 AM.",
        },
    )
    .unwrap();
    assert_ne!(after_window, first_id);
}
