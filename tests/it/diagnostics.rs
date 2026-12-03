use std::fs;

use crate::common::*;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::diagnostics::{DiagnosticsOptions, support_diagnostics_snapshot};
use prakari::integrations::{self, IntegrationKind};
use prakari::messaging::{
    self, ConsentSource, ConsentStatus, MessagingChannel, MessagingPurpose, NewMessagingConsent,
    NewPatientMessage,
};
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::offline_clock::{self, HeartbeatInput};
use prakari::patients::{self, NewPatient, NewPerson};

#[test]
fn support_diagnostics_snapshot_emits_health_telemetry_with_zero_phi_and_enforces_setup_office() {
    let books = books();
    let tech_id = "01JA0000000000000000000950";
    let fd_id = "01JA0000000000000000000951";
    insert_user_with_template(&books.db, tech_id, "tech_support", "it");
    insert_user_with_template(&books.db, fd_id, "front_desk_only", "fd");

    let phi_first = "Zephaniah";
    let phi_last = "Quigley";
    let phi_dob = "1979-08-23";
    let phi_phone = "+15558675309";
    let phi_email = "zeph.quigley@example.test";
    let phi_chart_num = "ZQ-9942";
    let phi_note = "Secret periodontal sensitivity note for Zephaniah";
    let phi_msg = "Confidential appointment reminder for Zephaniah Quigley";
    let phi_doc_path = "zeph-quigley-panorex-1979.png";
    let phi_sync_err = "Failed syncing Zephaniah Quigley record ZQ-9942";

    let person_id = patients::create_person(
        &books.db,
        &request("diag-person", "diag-person"),
        &NewPerson {
            first_name: phi_first,
            last_name: phi_last,
            birth_date: Some(date(phi_dob)),
            mobile_phone: Some(phi_phone),
            email: Some(phi_email),
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request("diag-patient", "diag-patient"),
        &NewPatient {
            practice_id: PRAKARI_PRACTICE,
            person_id: &person_id,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('practice', 'chart_number', ?1, ?2)",
        rusqlite::params![phi_chart_num, &patient_id],
    );

    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    notes::add_note_revision(
        &books.db,
        &request("diag-note", "diag-note"),
        &NewRevision::First {
            chart_id: &chart_id,
            body: phi_note,
        },
        &RevisionDetails::default(),
    )
    .unwrap();

    messaging::record_messaging_consent(
        &books.db,
        &request("diag-consent", "diag-consent"),
        &NewMessagingConsent {
            person_id: &person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    messaging::queue_patient_message(
        &books.db,
        &request("diag-msg", "diag-msg"),
        &NewPatientMessage {
            person_id: &person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            payload: phi_msg,
        },
    )
    .unwrap();

    let integration_id = integrations::register_integration(
        &books.db,
        PRAKARI_PRACTICE,
        "Imaging Bridge",
        IntegrationKind::Imaging,
        "Owner",
        None,
    )
    .unwrap();
    integrations::record_sync_failure(
        &books.db,
        &integration_id,
        phi_sync_err,
        &[("document", &chart_id)],
    )
    .unwrap();

    let owner_id = "01JA0000000000000000000952";
    insert_user_with_template(&books.db, owner_id, "owner_hb", "own");
    offline_clock::record_heartbeat(
        &books.db,
        &CommandRequest {
            user_id: owner_id,
            idempotency_key: "diag-hb",
            request_hash: "diag-hb",
        },
        &HeartbeatInput {
            office_pc_id: "OP-PC-01",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-23T19:00:02Z",
            limit_ms: Some(120_000),
        },
    )
    .unwrap();

    let share_dir = std::env::temp_dir().join(format!("prakari-diag-share-{}", std::process::id()));
    let _ = fs::create_dir_all(&share_dir);
    fs::write(share_dir.join(phi_doc_path), b"stub-image").unwrap();

    let fd_reader = Reader { user_id: fd_id };
    assert!(matches!(
        support_diagnostics_snapshot(
            &books.db,
            &fd_reader,
            DiagnosticsOptions {
                uptime_seconds: 42,
                database_path: None,
                document_share_path: Some(&share_dir),
                hosted_replication_configured: true,
            },
        ),
        Err(CommandError::Forbidden { .. })
    ));

    let tech_reader = Reader { user_id: tech_id };
    let snapshot = support_diagnostics_snapshot(
        &books.db,
        &tech_reader,
        DiagnosticsOptions {
            uptime_seconds: 42,
            database_path: None,
            document_share_path: Some(&share_dir),
            hosted_replication_configured: true,
        },
    )
    .unwrap();

    assert_eq!(snapshot.schema_kind, "prakari.support_diagnostics/v1");
    assert_eq!(snapshot.uptime_seconds, 42);
    assert_eq!(snapshot.integrity_check, "ok");
    assert!(snapshot.backup_health.hosted_replication_configured);
    assert_eq!(snapshot.offline_clock.len(), 1);
    assert_eq!(snapshot.offline_clock[0].office_pc_id, "OP-PC-01");
    assert_eq!(snapshot.outbox.pending_count, 1);
    assert_eq!(snapshot.integrations.len(), 1);
    assert_eq!(snapshot.integrations[0].unsynced_failed_count, 1);
    assert!(snapshot.document_share.configured);
    assert!(snapshot.document_share.readable);
    assert!(snapshot.document_share.writable);

    let json_text = serde_json::to_string_pretty(&snapshot).unwrap();
    let md_text = snapshot.render_markdown();
    for secret in [
        phi_first,
        phi_last,
        phi_dob,
        phi_phone,
        phi_email,
        phi_chart_num,
        phi_note,
        phi_msg,
        phi_doc_path,
        phi_sync_err,
        patient_id.as_str(),
        person_id.as_str(),
        chart_id.as_str(),
    ] {
        assert!(
            !json_text.contains(secret),
            "PHI string leaked in JSON diagnostics: {secret}"
        );
        assert!(
            !md_text.contains(secret),
            "PHI string leaked in Markdown diagnostics: {secret}"
        );
    }

    let audit_rows: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'support_diagnostics_snapshot' AND outcome = 'success'",
            [tech_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_rows, 1);

    let _ = fs::remove_dir_all(&share_dir);
}
