use crate::common::*;
use chrono::{Duration, TimeZone};
use chrono_tz::America::Denver;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::communication::{
    self, CommunicationChannel, CommunicationPreference, CommunicationPreferenceInput,
    MarketingConsent,
};
use prakari::dates::instant_text;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::outreach::{self, OutreachReason};
use prakari::patients::PersonError;
use prakari::permissions::Permission;
use prakari::registration;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const CHECK_FAILED: &str = "CHECK constraint failed";
const IMMUTABLE: &str = "marketing consent event is immutable";
const OPERATION: &str = "set_communication_preference";
const STAMP: &str = "2026-11-23T19:00:00.000Z";
const VIEW_ONLY: &str = "01JA0000000000000000000280";
const CHICAGO_READER: &str = "01JA0000000000000000000281";
const NO_VIEW_AUDITOR: &str = "01JA0000000000000000000282";
const FULL_AUDITOR: &str = "01JA0000000000000000000283";
const SECOND_EDITOR: &str = "01JA0000000000000000000284";
const CHAIR: &str = "01JA0000000000000000000390";
const EXAM: &str = "01JA0000000000000000000391";

fn command_row(books: &Books, id: &str) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, ?3, ?1, 'hash', '', ?4)",
        rusqlite::params![id, PRAKARI_ACTOR, OPERATION, STAMP],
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

fn seed_due_recall_patient(
    books: &Books,
    tag: &str,
    first: &str,
    last: &str,
    office_id: &str,
) -> String {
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
    let (patient_id, _) = new_patient(&books.db, tag, first, last);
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
        [office_id, &patient_id],
    );
    clinical::complete_procedure(
        &books.db,
        &request(&format!("prophy-{tag}"), &format!("prophy-{tag}")),
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: CODE,
            service_date: date("2026-01-10"),
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    patient_id
}

fn book_within_24h(books: &Books, key: &str, patient_id: &str) -> String {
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
    let range = |start: &'static str, end: &'static str| LocalRange {
        starts_local: Some(start),
        ends_local: Some(end),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range("2026-11-04T09:00:00", "2026-11-04T09:30:00"),
            operatory: Some(ResourceSegment {
                resource_id: CHAIR,
                range: range("2026-11-04T09:00:00", "2026-11-04T09:30:00"),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range("2026-11-04T09:00:00", "2026-11-04T09:30:00"),
            }),
            hygienist: None,
            appointment_type_id: Some(EXAM),
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn communication_preference_and_marketing_consent_schema_checks_indexes_and_immutability() {
    let books = books();
    command_row(&books, "cmd-1");
    for (index, expected) in [
        (
            "patient_communication_preference_captured_by",
            vec!["captured_by"],
        ),
        (
            "patient_communication_preference_command",
            vec!["command_id"],
        ),
        (
            "patient_marketing_consent_event_patient",
            vec!["patient_id", "position"],
        ),
        (
            "patient_marketing_consent_event_recorded_by",
            vec!["recorded_by"],
        ),
        (
            "patient_marketing_consent_event_command",
            vec!["command_id"],
        ),
    ] {
        assert_eq!(index_columns(&books, index), expected, "{index}");
    }

    let bad_channel = books.db.conn().execute(
        "INSERT INTO patient_communication_preference \
         (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
         VALUES (?1, 'fax', 0, '2026-11-03', ?2, ?3, 'cmd-1')",
        rusqlite::params![books.patient_id, PRAKARI_ACTOR, STAMP],
    );
    assert!(bad_channel.unwrap_err().to_string().contains(CHECK_FAILED));

    let bad_voicemail = books.db.conn().execute(
        "INSERT INTO patient_communication_preference \
         (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
         VALUES (?1, 'text', 2, '2026-11-03', ?2, ?3, 'cmd-1')",
        rusqlite::params![books.patient_id, PRAKARI_ACTOR, STAMP],
    );
    assert!(
        bad_voicemail
            .unwrap_err()
            .to_string()
            .contains(CHECK_FAILED)
    );

    let bad_date = books.db.conn().execute(
        "INSERT INTO patient_communication_preference \
         (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
         VALUES (?1, 'text', 0, '11/03/2026', ?2, ?3, 'cmd-1')",
        rusqlite::params![books.patient_id, PRAKARI_ACTOR, STAMP],
    );
    assert!(bad_date.unwrap_err().to_string().contains(CHECK_FAILED));

    let bad_updated = books.db.conn().execute(
        "INSERT INTO patient_communication_preference \
         (patient_id, preferred_channel, allow_voicemail, captured_on, captured_by, updated_at, command_id) \
         VALUES (?1, 'text', 0, '2026-11-03', ?2, '', 'cmd-1')",
        rusqlite::params![books.patient_id, PRAKARI_ACTOR],
    );
    assert!(bad_updated.unwrap_err().to_string().contains(CHECK_FAILED));

    let bad_opted_out = books.db.conn().execute(
        "INSERT INTO patient_marketing_consent_event \
         (id, position, patient_id, opted_out, occurred_at, recorded_by, command_id) \
         VALUES ('evt-bad-1', 1, ?1, 2, ?2, ?3, 'cmd-1')",
        rusqlite::params![books.patient_id, STAMP, PRAKARI_ACTOR],
    );
    assert!(
        bad_opted_out
            .unwrap_err()
            .to_string()
            .contains(CHECK_FAILED)
    );

    let bad_occurred = books.db.conn().execute(
        "INSERT INTO patient_marketing_consent_event \
         (id, position, patient_id, opted_out, occurred_at, recorded_by, command_id) \
         VALUES ('evt-bad-2', 1, ?1, 1, '', ?2, 'cmd-1')",
        rusqlite::params![books.patient_id, PRAKARI_ACTOR],
    );
    assert!(bad_occurred.unwrap_err().to_string().contains(CHECK_FAILED));

    let bad_position = books.db.conn().execute(
        "INSERT INTO patient_marketing_consent_event \
         (id, position, patient_id, opted_out, occurred_at, recorded_by, command_id) \
         VALUES ('evt-bad-3', 0, ?1, 1, ?2, ?3, 'cmd-1')",
        rusqlite::params![books.patient_id, STAMP, PRAKARI_ACTOR],
    );
    assert!(bad_position.unwrap_err().to_string().contains(CHECK_FAILED));

    books
        .db
        .conn()
        .execute(
            "INSERT INTO patient_marketing_consent_event \
             (id, position, patient_id, opted_out, occurred_at, recorded_by, command_id) \
             VALUES ('evt-1', 1, ?1, 1, ?2, ?3, 'cmd-1')",
            rusqlite::params![books.patient_id, STAMP, PRAKARI_ACTOR],
        )
        .unwrap();

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE patient_marketing_consent_event SET opted_out = 0 WHERE id = 'evt-1'",
            [],
        )
        .unwrap_err();
    assert!(update_err.to_string().contains(IMMUTABLE), "{update_err}");

    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM patient_marketing_consent_event WHERE id = 'evt-1'",
            [],
        )
        .unwrap_err();
    assert!(delete_err.to_string().contains(IMMUTABLE), "{delete_err}");
}

#[test]
fn set_communication_preference_captures_home_office_local_date_audits_changes_and_replays() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    assert_eq!(books.db.now_utc().date(), date("2026-11-04"));
    let saved = communication::set_communication_preference(
        &books.db,
        &request("pref-1", "hash-1"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();
    assert_eq!(
        saved,
        CommunicationPreference {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
            captured_on: date("2026-11-03"),
        }
    );
    assert_eq!(saved.delivery_rule(), "Text only · no voicemail");
    let captured_by: String = books
        .db
        .conn()
        .query_row(
            "SELECT captured_by FROM patient_communication_preference WHERE patient_id = ?1",
            [&books.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(captured_by, PRAKARI_ACTOR);

    let replayed = communication::set_communication_preference(
        &books.db,
        &request("pref-1", "hash-1"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();
    assert_eq!(replayed, saved);

    let reused = communication::set_communication_preference(
        &books.db,
        &request("pref-1", "hash-different"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Email,
            allow_voicemail: true,
        },
    );
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    insert_user(&books.db, SECOND_EDITOR, "Second Editor");
    create_role(
        &books.db,
        SECOND_EDITOR,
        "Second Editor",
        &[Permission::PatientEdit],
    );
    assign_role(&books.db, SECOND_EDITOR, SECOND_EDITOR, None);

    books.db.set_clock(Clock::Fixed(
        Denver
            .with_ymd_and_hms(2026, 11, 5, 10, 0, 0)
            .unwrap()
            .fixed_offset(),
    ));
    let updated = communication::set_communication_preference(
        &books.db,
        &request_by(SECOND_EDITOR, "pref-2", "hash-2"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Phone,
            allow_voicemail: false,
        },
    )
    .unwrap();
    assert_eq!(updated.preferred_channel, CommunicationChannel::Phone);
    assert_eq!(updated.captured_on, date("2026-11-05"));
    let updated_captured_by: String = books
        .db
        .conn()
        .query_row(
            "SELECT captured_by FROM patient_communication_preference WHERE patient_id = ?1",
            [&books.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(updated_captured_by, SECOND_EDITOR);
    assert_eq!(
        communication::set_communication_preference(
            &books.db,
            &request("pref-1", "hash-1"),
            &books.patient_id,
            CommunicationPreferenceInput {
                preferred_channel: CommunicationChannel::Text,
                allow_voicemail: false,
            },
        )
        .unwrap(),
        saved
    );

    let audit_rows = count(
        &books.db,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'set_communication_preference' AND outcome = 'success'",
    );
    assert_eq!(audit_rows, 2);

    let view = registration::registration_view(
        &books.db,
        &Reader {
            user_id: PRAKARI_ACTOR,
        },
        &books.patient_id,
    )
    .unwrap()
    .unwrap();
    assert_eq!(view.communication_preference, Some(updated));
}

#[test]
fn marketing_opt_out_appends_immutable_timestamped_history_and_refuses_send_across_all_channels() {
    let mut books = books();
    let first_instant = local_evening_of_service_date_when_utc_is_already_the_next_day();
    books.db.set_clock(Clock::Fixed(first_instant));
    let opted_out = communication::set_marketing_opt_out(
        &books.db,
        &request("opt-1", "opt-1"),
        &books.patient_id,
        true,
    )
    .unwrap();
    assert_eq!(
        opted_out,
        MarketingConsent {
            opted_out: true,
            occurred_at: first_instant.naive_utc(),
        }
    );
    let replayed_opt_out = communication::set_marketing_opt_out(
        &books.db,
        &request("opt-1", "opt-1"),
        &books.patient_id,
        true,
    )
    .unwrap();
    assert_eq!(replayed_opt_out, opted_out);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM patient_marketing_consent_event"
        ),
        1
    );
    let reused_opt_out = communication::set_marketing_opt_out(
        &books.db,
        &request("opt-1", "opt-1-different"),
        &books.patient_id,
        false,
    );
    assert!(matches!(
        reused_opt_out,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    for (idx, channel) in [
        CommunicationChannel::Text,
        CommunicationChannel::Phone,
        CommunicationChannel::Email,
        CommunicationChannel::Mail,
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("send-blocked-{idx}");
        let refused = communication::send_marketing_message(
            &books.db,
            &request(&key, &key),
            &books.patient_id,
            channel,
        );
        assert!(
            matches!(
                refused,
                Err(CommandError::Person(PersonError::MarketingOptedOut { opted_out_on }))
                    if opted_out_on == date("2026-11-03")
            ),
            "{channel:?}: {refused:?}"
        );
    }

    insert_user(&books.db, SECOND_EDITOR, "Second Editor");
    create_role(
        &books.db,
        SECOND_EDITOR,
        "Second Editor",
        &[Permission::PatientEdit],
    );
    assign_role(&books.db, SECOND_EDITOR, SECOND_EDITOR, None);

    let second_instant = first_instant + Duration::days(2);
    books.db.set_clock(Clock::Fixed(second_instant));
    let opted_in = communication::set_marketing_opt_out(
        &books.db,
        &request_by(SECOND_EDITOR, "opt-2", "opt-2"),
        &books.patient_id,
        false,
    )
    .unwrap();
    assert_eq!(
        opted_in,
        MarketingConsent {
            opted_out: false,
            occurred_at: second_instant.naive_utc(),
        }
    );
    assert_eq!(
        communication::set_marketing_opt_out(
            &books.db,
            &request("opt-1", "opt-1"),
            &books.patient_id,
            true,
        )
        .unwrap(),
        opted_out
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM patient_marketing_consent_event"
        ),
        2
    );
    let stored_events: Vec<(i64, String, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT position, occurred_at, recorded_by \
             FROM patient_marketing_consent_event ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        stored_events,
        vec![
            (
                1,
                instant_text(first_instant.naive_utc()),
                PRAKARI_ACTOR.to_string(),
            ),
            (
                2,
                instant_text(second_instant.naive_utc()),
                SECOND_EDITOR.to_string(),
            ),
        ]
    );

    communication::set_communication_preference(
        &books.db,
        &request("pref-text", "pref-text"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();
    let wrong_channel = communication::send_marketing_message(
        &books.db,
        &request("send-email", "send-email"),
        &books.patient_id,
        CommunicationChannel::Email,
    );
    assert!(matches!(
        wrong_channel,
        Err(CommandError::Person(PersonError::ChannelNotPermitted {
            preferred: CommunicationChannel::Text
        }))
    ));
    communication::send_marketing_message(
        &books.db,
        &request("send-text", "send-text"),
        &books.patient_id,
        CommunicationChannel::Text,
    )
    .unwrap();

    outreach::set_outreach_stop(
        &books.db,
        &request("stop-1", "stop-1"),
        &books.patient_id,
        Some(OutreachReason::DoNotContact),
    )
    .unwrap();
    let stopped = communication::send_marketing_message(
        &books.db,
        &request("send-after-stop", "send-after-stop"),
        &books.patient_id,
        CommunicationChannel::Text,
    );
    assert!(matches!(
        stopped,
        Err(CommandError::Person(PersonError::OutreachStopped {
            reason: OutreachReason::DoNotContact,
            ..
        }))
    ));
}

#[test]
fn opted_out_patient_is_excluded_from_campaigns_across_channels_but_keeps_text_only_appointment_reminders()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    insert_prakari_chicago_office(&books.db);
    let opted_out_patient =
        seed_due_recall_patient(&books, "opted-out", "Nora", "Vance", PRAKARI_OFFICE);
    let eligible_text_patient =
        seed_due_recall_patient(&books, "eligible-text", "Milo", "Shaw", PRAKARI_OFFICE);
    let eligible_chicago_patient =
        seed_due_recall_patient(&books, "chicago", "Zara", "Kim", PRAKARI_CHICAGO_OFFICE);

    communication::set_communication_preference(
        &books.db,
        &request("pref-nora", "pref-nora"),
        &opted_out_patient,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();
    communication::set_marketing_opt_out(
        &books.db,
        &request("opt-nora", "opt-nora"),
        &opted_out_patient,
        true,
    )
    .unwrap();
    communication::set_communication_preference(
        &books.db,
        &request("pref-milo", "pref-milo"),
        &eligible_text_patient,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();

    let appointment_id = book_within_24h(&books, "nora-appt", &opted_out_patient);
    let actor = Reader {
        user_id: PRAKARI_ACTOR,
    };

    for channel in [
        None,
        Some(CommunicationChannel::Text),
        Some(CommunicationChannel::Phone),
        Some(CommunicationChannel::Email),
        Some(CommunicationChannel::Mail),
    ] {
        let recipients =
            communication::marketing_campaign_recipients(&books.db, &actor, channel).unwrap();
        assert!(
            !recipients
                .iter()
                .any(|row| row.patient_id == opted_out_patient),
            "opted-out patient leaked into channel {channel:?}"
        );
    }

    let text_recipients = communication::marketing_campaign_recipients(
        &books.db,
        &actor,
        Some(CommunicationChannel::Text),
    )
    .unwrap();
    assert!(
        text_recipients
            .iter()
            .any(|row| row.patient_id == eligible_text_patient
                && row.delivery_rule.as_deref() == Some("Text only · no voicemail"))
    );
    let email_recipients = communication::marketing_campaign_recipients(
        &books.db,
        &actor,
        Some(CommunicationChannel::Email),
    )
    .unwrap();
    assert!(
        !email_recipients
            .iter()
            .any(|row| row.patient_id == eligible_text_patient)
    );
    assert!(
        email_recipients
            .iter()
            .any(|row| row.patient_id == eligible_chicago_patient)
    );

    insert_user(&books.db, CHICAGO_READER, "Chicago Desk");
    create_role(
        &books.db,
        CHICAGO_READER,
        "Chicago Desk",
        &[Permission::ScheduleView],
    );
    assign_role(
        &books.db,
        CHICAGO_READER,
        CHICAGO_READER,
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let chicago_recipients = communication::marketing_campaign_recipients(
        &books.db,
        &Reader {
            user_id: CHICAGO_READER,
        },
        None,
    )
    .unwrap();
    assert_eq!(
        chicago_recipients
            .iter()
            .map(|row| row.patient_id.as_str())
            .collect::<Vec<_>>(),
        vec![eligible_chicago_patient.as_str()]
    );

    let campaign_report = catalog::run_report(
        &books.db,
        &actor,
        "recall_outreach",
        &ReportRequest {
            office_id: Some(PRAKARI_OFFICE.to_string()),
            group_by: Some("campaign".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(campaign_report.rows.len(), 1);
    assert_eq!(campaign_report.rows[0].key, eligible_text_patient);
    assert_eq!(
        campaign_report.rows[0].cells[2],
        Cell::Text("Text only · no voicemail".to_string())
    );

    let unconfirmed = catalog::run_report(
        &books.db,
        &actor,
        "unconfirmed",
        &ReportRequest {
            office_id: Some(PRAKARI_OFFICE.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let nora_row = unconfirmed
        .rows
        .iter()
        .find(|row| row.key == appointment_id)
        .expect("opted-out patient stays on appointment reminders");
    assert_eq!(
        nora_row.cells[6],
        Cell::Text("Text only · no voicemail".to_string())
    );

    let target = communication::appointment_reminder_target(&books.db, &actor, &appointment_id)
        .unwrap()
        .unwrap();
    assert_eq!(target.channel, Some(CommunicationChannel::Text));
    assert!(!target.allow_voicemail);
    assert_eq!(target.captured_on, Some(date("2026-11-03")));
    assert_eq!(
        target.delivery_rule.as_deref(),
        Some("Text only · no voicemail")
    );
    assert!(target.marketing_opted_out);
    assert!(
        target
            .check_delivery(CommunicationChannel::Text, false)
            .is_ok()
    );
    assert!(matches!(
        target.check_delivery(CommunicationChannel::Text, true),
        Err(PersonError::VoicemailNotAllowed)
    ));
    assert!(matches!(
        target.check_delivery(CommunicationChannel::Phone, true),
        Err(PersonError::VoicemailNotAllowed)
    ));
    assert!(matches!(
        target.check_delivery(CommunicationChannel::Phone, false),
        Err(PersonError::ChannelNotPermitted {
            preferred: CommunicationChannel::Text
        })
    ));
    assert!(matches!(
        target.check_delivery(CommunicationChannel::Email, false),
        Err(PersonError::ChannelNotPermitted {
            preferred: CommunicationChannel::Text
        })
    ));
    assert!(
        communication::appointment_reminder_target(
            &books.db,
            &Reader {
                user_id: CHICAGO_READER
            },
            &appointment_id,
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn communication_commands_check_permission_before_lookup_and_refuse_inactive_patient() {
    let books = books();
    insert_user(&books.db, VIEW_ONLY, "View Only");
    create_role(
        &books.db,
        VIEW_ONLY,
        "View Only",
        &[Permission::PatientView],
    );
    assign_role(&books.db, VIEW_ONLY, VIEW_ONLY, None);

    for target in [&books.patient_id, "01JD00000000000000000099ZZ"] {
        let pref_denied = communication::set_communication_preference(
            &books.db,
            &request_by(VIEW_ONLY, &format!("p-{target}"), "h"),
            target,
            CommunicationPreferenceInput {
                preferred_channel: CommunicationChannel::Text,
                allow_voicemail: false,
            },
        );
        assert!(matches!(
            pref_denied,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
        let opt_denied = communication::set_marketing_opt_out(
            &books.db,
            &request_by(VIEW_ONLY, &format!("o-{target}"), "h"),
            target,
            true,
        );
        assert!(matches!(
            opt_denied,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
    }

    let missing_pref = communication::set_communication_preference(
        &books.db,
        &request("missing-pref", "missing-pref"),
        "01JD00000000000000000099ZZ",
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    );
    assert!(matches!(
        missing_pref,
        Err(CommandError::Person(PersonError::UnknownPatient))
    ));

    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&books.patient_id],
    );
    let inactive_pref = communication::set_communication_preference(
        &books.db,
        &request("inactive-pref", "inactive-pref"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    );
    assert!(matches!(
        inactive_pref,
        Err(CommandError::Person(PersonError::PatientNotActive))
    ));
    let inactive_opt = communication::set_marketing_opt_out(
        &books.db,
        &request("inactive-opt", "inactive-opt"),
        &books.patient_id,
        true,
    );
    assert!(matches!(
        inactive_opt,
        Err(CommandError::Person(PersonError::PatientNotActive))
    ));
}

#[test]
fn patient_audit_renders_communication_changes_and_withholds_values_without_patient_view() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        local_evening_of_service_date_when_utc_is_already_the_next_day(),
    ));
    communication::set_communication_preference(
        &books.db,
        &request("audit-pref", "audit-pref"),
        &books.patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: false,
        },
    )
    .unwrap();
    communication::set_marketing_opt_out(
        &books.db,
        &request("audit-opt", "audit-opt"),
        &books.patient_id,
        true,
    )
    .unwrap();

    insert_user(&books.db, NO_VIEW_AUDITOR, "No View Auditor");
    create_role(
        &books.db,
        NO_VIEW_AUDITOR,
        "No View Auditor",
        &[Permission::SecurityAuditView],
    );
    assign_role(&books.db, NO_VIEW_AUDITOR, NO_VIEW_AUDITOR, None);

    insert_user(&books.db, FULL_AUDITOR, "Full Auditor");
    create_role(
        &books.db,
        FULL_AUDITOR,
        "Full Auditor",
        &[Permission::SecurityAuditView, Permission::PatientView],
    );
    assign_role(&books.db, FULL_AUDITOR, FULL_AUDITOR, None);

    let full = catalog::run_report(
        &books.db,
        &Reader {
            user_id: FULL_AUDITOR,
        },
        "patient_audit",
        &ReportRequest {
            patient_id: Some(books.patient_id.clone()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let fields: Vec<(&str, &str)> = full
        .rows
        .iter()
        .filter_map(|row| match (&row.cells[4], &row.cells[6]) {
            (Cell::Text(field), Cell::Text(after)) => Some((field.as_str(), after.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        fields.contains(&("Preferred channel", "Text")),
        "{fields:?}"
    );
    assert!(fields.contains(&("Allow voicemail", "No")), "{fields:?}");
    assert!(
        fields.contains(&("Marketing opted out", "Yes")),
        "{fields:?}"
    );

    let withheld = catalog::run_report(
        &books.db,
        &Reader {
            user_id: NO_VIEW_AUDITOR,
        },
        "patient_audit",
        &ReportRequest {
            patient_id: Some(books.patient_id.clone()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let withheld_fields: Vec<(&str, &str)> = withheld
        .rows
        .iter()
        .filter_map(|row| match (&row.cells[4], &row.cells[6]) {
            (Cell::Text(field), Cell::Text(after)) => Some((field.as_str(), after.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        withheld_fields.contains(&("Preferred channel", "Withheld")),
        "{withheld_fields:?}"
    );
    assert!(
        withheld_fields.contains(&("Marketing opted out", "Withheld")),
        "{withheld_fields:?}"
    );
}
