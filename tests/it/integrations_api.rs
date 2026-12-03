use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use prakari::access;
use prakari::api_clients::{
    self, ApiClientAuthError, ApiClientOpError, NewApiClient, authenticate_api_client,
    create_api_client, list_api_clients, revoke_api_client, v1_book_appointment, v1_ingest_image,
    v1_read_appointments, v1_read_production, v1_take_payment,
};
use prakari::breakglass::NotificationKind;
use prakari::charges;
use prakari::claims::{self, NewClaim};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::Clock;
use prakari::documents::{self, DocumentError, DocumentKind};
use prakari::ids::new_ulid;
use prakari::imaging_bridge::{self, BridgeImageInput, ImagingBridgeError};
use prakari::integrations::{
    self, IntegrationAction, IntegrationError, IntegrationEvent, IntegrationKind,
    IntegrationRefusal, IntegrationStatus, SyncRecordAction, SyncRecordEvent, SyncRecordRefusal,
    SyncRecordStatus, allowed_actions, pause_integration, record_sync_failure,
    register_integration, rerun_unsynced_records, resume_integration, sync_record_allowed_actions,
    sync_record_transition, transition,
};
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson, NewResponsibleParty};
use prakari::permissions::Permission;
use prakari::receipts::{NewPayment, Tender};
use prakari::registration::{self, CoverageOrdinal, NewCoverage, SubscriberRelationship};
use prakari::schedule::NewAppointment;
use rusqlite::{ErrorCode, params};

use crate::common::{
    PRAKARI_ACTOR, PRAKARI_CHICAGO_OFFICE, PRAKARI_OFFICE, PRAKARI_OTHER_PROVIDER,
    PRAKARI_PRACTICE, PRAKARI_PROVIDER, books, insert_prakari_chicago_office,
    insert_prakari_provider, insert_prakari_provider_office, insert_user_with_template,
    unique_temp_dir,
};

const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE,
];

fn dicom_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    bytes.extend_from_slice(b"DICM");
    bytes.extend_from_slice(b"CBCT-IMPLANT-PLANNING-VOLUME-DATA");
    bytes
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn fixed_utc(instant: NaiveDateTime) -> Clock {
    Clock::Fixed(instant.and_utc().fixed_offset())
}

fn indexed_columns(db: &prakari::db::Db, table: &str) -> Vec<Vec<String>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let names: Vec<String> = stmt
        .query_map([table], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut groups = Vec::new();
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
        groups.push(cols);
    }
    groups
}

fn has_index_starting_with(groups: &[Vec<String>], column: &str) -> bool {
    groups
        .iter()
        .any(|cols| cols.first().map(String::as_str) == Some(column))
}

#[test]
fn every_integration_state_and_event_follows_the_transition_table() {
    use IntegrationAction::{Pause as ActPause, Rerun as ActRerun, Resume as ActResume};
    use IntegrationEvent::{Pause, Resume, SyncFailed, SyncSucceeded};
    use IntegrationRefusal::{AlreadyPaused, IntegrationPaused, NotPaused};
    use IntegrationStatus::{Failing, Healthy, Paused};

    let expected: [(
        (IntegrationStatus, IntegrationEvent),
        Result<IntegrationStatus, IntegrationRefusal>,
    ); 12] = [
        ((Healthy, SyncSucceeded), Ok(Healthy)),
        ((Healthy, SyncFailed), Ok(Failing)),
        ((Healthy, Pause), Ok(Paused)),
        ((Healthy, Resume), Err(NotPaused)),
        ((Failing, SyncSucceeded), Ok(Healthy)),
        ((Failing, SyncFailed), Ok(Failing)),
        ((Failing, Pause), Ok(Paused)),
        ((Failing, Resume), Err(NotPaused)),
        ((Paused, SyncSucceeded), Err(IntegrationPaused)),
        ((Paused, SyncFailed), Err(IntegrationPaused)),
        ((Paused, Pause), Err(AlreadyPaused)),
        ((Paused, Resume), Ok(Healthy)),
    ];
    assert_eq!(
        expected.len(),
        IntegrationStatus::ALL.len() * IntegrationEvent::ALL.len()
    );
    for ((state, event), outcome) in expected {
        assert_eq!(transition(state, event), outcome, "{state:?} + {event:?}");
    }
    assert_eq!(allowed_actions(Healthy), vec![ActPause]);
    assert_eq!(allowed_actions(Failing), vec![ActRerun, ActPause]);
    assert_eq!(allowed_actions(Paused), vec![ActResume]);
}

#[test]
fn every_integration_sync_record_state_and_event_follows_the_transition_table() {
    use SyncRecordAction::Rerun as ActRerun;
    use SyncRecordEvent::{Rerun, SyncFailed, SyncSucceeded};
    use SyncRecordRefusal::AlreadySynced;
    use SyncRecordStatus::{Failed, Pending, Synced};

    let expected: [(
        (SyncRecordStatus, SyncRecordEvent),
        Result<SyncRecordStatus, SyncRecordRefusal>,
    ); 9] = [
        ((Pending, SyncSucceeded), Ok(Synced)),
        ((Pending, SyncFailed), Ok(Failed)),
        ((Pending, Rerun), Ok(Synced)),
        ((Failed, SyncSucceeded), Ok(Synced)),
        ((Failed, SyncFailed), Ok(Failed)),
        ((Failed, Rerun), Ok(Synced)),
        ((Synced, SyncSucceeded), Err(AlreadySynced)),
        ((Synced, SyncFailed), Err(AlreadySynced)),
        ((Synced, Rerun), Err(AlreadySynced)),
    ];
    assert_eq!(
        expected.len(),
        SyncRecordStatus::ALL.len() * SyncRecordEvent::ALL.len()
    );
    for ((state, event), outcome) in expected {
        assert_eq!(
            sync_record_transition(state, event),
            outcome,
            "{state:?} + {event:?}"
        );
    }
    assert_eq!(sync_record_allowed_actions(Pending), vec![ActRerun]);
    assert_eq!(sync_record_allowed_actions(Failed), vec![ActRerun]);
    assert_eq!(
        sync_record_allowed_actions(Synced),
        Vec::<SyncRecordAction>::new()
    );
}

#[test]
fn api_client_and_integration_tables_enforce_checks_immutability_and_every_foreign_key_is_indexed()
{
    let books = books();
    let conn = books.db.conn();

    for (table, fk_col) in [
        ("api_client", "practice_id"),
        ("api_client", "office_id"),
        ("api_client", "created_by"),
        ("api_client", "revoked_by"),
        ("api_client", "command_id"),
        ("api_client_log", "api_client_id"),
        ("integration", "practice_id"),
        ("integration_sync_record", "integration_id"),
        ("notification", "integration_id"),
    ] {
        let groups = indexed_columns(&books.db, table);
        assert!(
            has_index_starting_with(&groups, fk_col),
            "missing index on {table}.{fk_col}: {groups:?}"
        );
    }

    let owner = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &owner, "Owner", "own");
    let created = create_api_client(
        &books.db,
        &req(&owner, "schema-client"),
        &NewApiClient {
            name: "Analytics Vendor",
            scopes: &["report.production"],
            office_id: None,
            acting_user_id: None,
            rate_limit_per_minute: Some(10),
            sandbox: false,
        },
    )
    .unwrap();
    let log_id = api_clients::record_api_client_log(
        &books.db,
        &created.id,
        "GET",
        "/api/v1/production",
        200,
        false,
    )
    .unwrap();

    let update_err = conn
        .execute(
            "UPDATE api_client_log SET status = 500 WHERE id = ?1",
            [&log_id],
        )
        .unwrap_err();
    assert_eq!(
        update_err.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );
    let delete_err = conn
        .execute("DELETE FROM api_client_log WHERE id = ?1", [&log_id])
        .unwrap_err();
    assert_eq!(
        delete_err.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );

    let bad_rate = conn
        .execute(
            "INSERT INTO api_client \
             (id, practice_id, name, key_prefix, key_hash, scopes, rate_limit_per_minute, sandbox, created_at, created_by, command_id) \
             SELECT 'bad-rate', practice_id, 'Bad', 'pk_live_', \
                    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', \
                    '[]', 0, 0, '2026-11-25T10:00:00.000Z', created_by, command_id \
             FROM api_client WHERE id = ?1",
            [&created.id],
        )
        .unwrap_err();
    assert_eq!(
        bad_rate.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );

    let bad_integration = conn
        .execute(
            "INSERT INTO integration \
             (id, practice_id, name, kind, alert_role_name, status) \
             VALUES ('bad-int', ?1, 'Broken', 'analytics', 'Owner', 'failing')",
            [PRAKARI_PRACTICE],
        )
        .unwrap_err();
    assert_eq!(
        bad_integration.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );

    let integration_id = register_integration(
        &books.db,
        PRAKARI_PRACTICE,
        "Schema Check Feed",
        IntegrationKind::Analytics,
        "Owner",
        None,
    )
    .unwrap();
    let bad_sync = conn
        .execute(
            "INSERT INTO integration_sync_record \
             (id, integration_id, entity_type, entity_id, status) \
             VALUES ('bad-rec', ?1, 'appointment', 'a1', 'synced')",
            [&integration_id],
        )
        .unwrap_err();
    assert_eq!(
        bad_sync.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );
}

#[test]
fn imaging_bridge_ingests_periapical_on_tooth_14_without_manual_import_attaches_to_claim_and_retrieves_cbct_volume()
 {
    let mut books = books();
    let share = unique_temp_dir("imaging-bridge-share");
    let drop_dir = unique_temp_dir("imaging-bridge-drop");
    fs::create_dir_all(&*share).unwrap();
    fs::create_dir_all(&*drop_dir).unwrap();
    books.db.set_share_root(share.to_path_buf());

    let imaging_id = register_integration(
        &books.db,
        PRAKARI_PRACTICE,
        "Imaging bridge",
        IntegrationKind::Imaging,
        "Office manager",
        None,
    )
    .unwrap();

    let service_day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    let ingested_pa = imaging_bridge::ingest_image(
        &books.db,
        &req(PRAKARI_ACTOR, "ingest-pa-14"),
        &BridgeImageInput {
            chart_id: None,
            patient_id: Some(&books.patient_id),
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: Some(service_day),
            provider_id: Some(PRAKARI_PROVIDER),
            procedure_id: None,
            file_name: "pa-tooth-14.png",
            bytes: PNG_BYTES,
        },
    )
    .unwrap();

    assert_eq!(ingested_pa.chart_id, books.chart_id);
    assert_eq!(ingested_pa.patient_id, books.patient_id);
    assert_eq!(ingested_pa.kind, "radiograph");
    assert_eq!(ingested_pa.media_type, "image/png");
    assert_eq!(ingested_pa.teeth, vec!["14"]);

    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let listed = documents::chart_documents(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, ingested_pa.document_id);
    assert_eq!(listed[0].teeth, vec!["14"]);
    assert_eq!(listed[0].kind, "radiograph");

    let attachable = claims::attachable_documents(&books.db, &reader, &books.patient_id).unwrap();
    assert!(attachable.iter().any(|doc| {
        doc.document_id == ingested_pa.document_id
            && doc.kind == "radiograph"
            && doc.teeth == vec!["14"]
    }));

    let code_id = crate::common::CODE;
    let completed = clinical::complete_procedure(
        &books.db,
        &req(PRAKARI_ACTOR, "complete-crown-14"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: code_id,
            service_date: service_day,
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
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
    let carrier_id = new_ulid(&books.db).unwrap();
    let plan_id = new_ulid(&books.db).unwrap();
    books
        .db
        .conn()
        .execute(
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
            params![carrier_id, PRAKARI_PRACTICE],
        )
        .unwrap();
    books
        .db
        .conn()
        .execute(
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')",
            params![plan_id, PRAKARI_PRACTICE, carrier_id],
        )
        .unwrap();
    let coverage_id = registration::add_coverage(
        &books.db,
        &req(PRAKARI_ACTOR, "cov-14"),
        &NewCoverage {
            patient_id: &books.patient_id,
            insurance_plan_id: &plan_id,
            ordinal: CoverageOrdinal::Primary,
            subscriber_person_id: &books.person_id,
            member_id: Some("MEM14"),
            group_number: Some("G1"),
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            demote_existing_primary: false,
        },
    )
    .unwrap();
    let claim_id = claims::create_claim_with_documents(
        &books.db,
        &req(PRAKARI_ACTOR, "claim-with-bridge-pa"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: &coverage_id,
            procedure_ids: &[&completed.procedure_id],
        },
        &[&ingested_pa.document_id],
    )
    .unwrap();
    let patient_claims = claims::patient_claims(&books.db, &reader, &books.patient_id).unwrap();
    let created_claim = patient_claims
        .claims
        .iter()
        .find(|claim| claim.claim_id == claim_id)
        .unwrap();
    assert_eq!(created_claim.attachments.len(), 1);
    assert_eq!(
        created_claim.attachments[0].document_id,
        ingested_pa.document_id
    );

    let cbct_data = dicom_bytes();
    fs::write(drop_dir.join("implant-14.dcm"), &cbct_data).unwrap();
    fs::write(
        drop_dir.join("implant-14.dcm.json"),
        format!(
            "{{\"patient_id\":\"{}\",\"tooth\":\"14\",\"kind\":\"cbct\",\"acquired_on\":\"2026-11-20\"}}",
            books.patient_id
        ),
    )
    .unwrap();
    let dropped =
        imaging_bridge::sync_imaging_drop(&books.db, &req(PRAKARI_ACTOR, "drop-cbct"), &drop_dir)
            .unwrap();
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].kind, "cbct");
    assert_eq!(dropped[0].media_type, "application/dicom");
    assert_eq!(dropped[0].teeth, vec!["14"]);

    let retrieved = documents::chart_document_file(
        &books.db,
        &reader,
        &books.chart_id,
        &dropped[0].document_id,
    )
    .unwrap();
    assert_eq!(retrieved.file_name, "implant-14.dcm");
    assert_eq!(retrieved.media_type, "application/dicom");
    assert_eq!(retrieved.bytes, cbct_data);

    let traversal = imaging_bridge::ingest_image(
        &books.db,
        &req(PRAKARI_ACTOR, "bad-name"),
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: None,
            provider_id: None,
            procedure_id: None,
            file_name: "../escape.png",
            bytes: PNG_BYTES,
        },
    );
    assert!(matches!(
        traversal,
        Err(CommandError::ImagingBridge(
            ImagingBridgeError::InvalidFileName
        ))
    ));

    let integration_last_success: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT last_success_at FROM integration WHERE id = ?1",
            [&imaging_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(integration_last_success.is_some());
}

#[test]
fn scoped_api_client_enforces_scopes_rate_limits_logs_reads_and_keeps_writes_idempotent() {
    let mut books = books();
    let share = unique_temp_dir("v1-api-share");
    fs::create_dir_all(&*share).unwrap();
    books.db.set_share_root(share.to_path_buf());

    let start = NaiveDateTime::parse_from_str("2026-11-24 14:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    books.db.set_clock(fixed_utc(start));

    let owner = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &owner, "Owner", "own");
    let owner_reader = Reader { user_id: &owner };

    let analytics = create_api_client(
        &books.db,
        &req(&owner, "create-analytics"),
        &NewApiClient {
            name: "Nightly Analytics Vendor",
            scopes: &["report.production", "schedule.view"],
            office_id: Some(PRAKARI_OFFICE),
            acting_user_id: None,
            rate_limit_per_minute: Some(2),
            sandbox: true,
        },
    )
    .unwrap();
    let raw_token = analytics.token.clone().unwrap();
    assert!(raw_token.starts_with("pk_sandbox_"));
    assert_eq!(analytics.scopes, vec!["report.production", "schedule.view"]);

    let stored_hash: String = books
        .db
        .conn()
        .query_row(
            "SELECT key_hash FROM api_client WHERE id = ?1",
            [&analytics.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(stored_hash, raw_token);
    assert_eq!(stored_hash.len(), 64);

    let authed_1 =
        authenticate_api_client(&books.db, &raw_token, "GET", "/api/v1/production").unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
    let prod = v1_read_production(&books.db, &authed_1, day, day, Some(PRAKARI_OFFICE)).unwrap();
    assert!(prod.is_empty());

    let authed_2 =
        authenticate_api_client(&books.db, &raw_token, "GET", "/api/v1/appointments").unwrap();
    let appts = v1_read_appointments(&books.db, &authed_2, day, day, Some(PRAKARI_OFFICE)).unwrap();
    assert!(appts.is_empty());

    let rate_limited = authenticate_api_client(&books.db, &raw_token, "GET", "/api/v1/production");
    assert!(matches!(
        rate_limited,
        Err(ApiClientAuthError::RateLimited {
            retry_after_seconds,
            sandbox: true,
        }) if (1..=60).contains(&retry_after_seconds)
    ));

    let listed = list_api_clients(&books.db, &owner_reader).unwrap();
    let summary = listed.iter().find(|c| c.id == analytics.id).unwrap();
    assert_eq!(summary.total_requests, 3);
    assert_eq!(summary.rate_limited_requests, 1);
    assert_eq!(summary.recent_logs.len(), 3);

    books.db.set_clock(fixed_utc(start + Duration::seconds(61)));
    let authed_3 =
        authenticate_api_client(&books.db, &raw_token, "POST", "/api/v1/payments").unwrap();
    let denied_payment = v1_take_payment(
        &books.db,
        &authed_3,
        "denied-pay-1",
        "denied-pay-1",
        &NewPayment {
            patient_id: &books.patient_id,
            tender: Tender::Card,
            amount_cents: 5000,
            source: None,
            allocations: None,
        },
    );
    assert!(matches!(
        denied_payment,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));
    let denied_imaging = v1_ingest_image(
        &books.db,
        &authed_3,
        "denied-img-1",
        "denied-img-1",
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: None,
            provider_id: None,
            procedure_id: None,
            file_name: "denied.png",
            bytes: PNG_BYTES,
        },
    );
    assert!(matches!(
        denied_imaging,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    let denied_integrations = api_clients::v1_list_integrations(&books.db, &authed_3);
    assert!(matches!(
        denied_integrations,
        Err(ApiClientOpError::Forbidden(Permission::SetupOffice))
    ));

    let writer = create_api_client(
        &books.db,
        &req(&owner, "create-writer"),
        &NewApiClient {
            name: "Booking & Terminal Client",
            scopes: &["schedule.book", "money.receive"],
            office_id: Some(PRAKARI_OFFICE),
            acting_user_id: None,
            rate_limit_per_minute: Some(60),
            sandbox: false,
        },
    )
    .unwrap();
    let writer_token = writer.token.clone().unwrap();
    assert!(writer_token.starts_with("pk_live_"));

    let chair = new_ulid(&books.db).unwrap();
    books
        .db
        .conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair 1')",
            params![chair, PRAKARI_OFFICE],
        )
        .unwrap();
    let writer_auth =
        authenticate_api_client(&books.db, &writer_token, "POST", "/api/v1/appointments").unwrap();
    let visit = LocalRange {
        starts_local: Some("2026-11-25T09:00:00"),
        ends_local: Some("2026-11-25T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booking = NewAppointment {
        patient_id: &books.patient_id,
        office_id: PRAKARI_OFFICE,
        visit,
        operatory: None,
        dentist: None,
        hygienist: None,
        appointment_type_id: None,
    };
    let first_appt = v1_book_appointment(
        &books.db,
        &writer_auth,
        "book-retry-key",
        "hash-a",
        &booking,
    )
    .unwrap();
    let second_appt = v1_book_appointment(
        &books.db,
        &writer_auth,
        "book-retry-key",
        "hash-a",
        &booking,
    )
    .unwrap();
    assert_eq!(first_appt, second_appt);
    let appt_count: i64 = books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM appointment", [], |row| row.get(0))
        .unwrap();
    assert_eq!(appt_count, 1);

    let payment = NewPayment {
        patient_id: &books.patient_id,
        tender: Tender::Card,
        amount_cents: 10_000,
        source: None,
        allocations: None,
    };
    let first_pay =
        v1_take_payment(&books.db, &writer_auth, "pay-retry-key", "hash-p", &payment).unwrap();
    let second_pay =
        v1_take_payment(&books.db, &writer_auth, "pay-retry-key", "hash-p", &payment).unwrap();
    assert_eq!(first_pay.receipt_id, second_pay.receipt_id);
    let receipt_count: i64 = books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM receipt", [], |row| row.get(0))
        .unwrap();
    assert_eq!(receipt_count, 1);

    revoke_api_client(&books.db, &req(&owner, "revoke-analytics"), &analytics.id).unwrap();
    let revoked = authenticate_api_client(&books.db, &raw_token, "GET", "/api/v1/production");
    assert!(matches!(revoked, Err(ApiClientAuthError::Revoked)));
}

#[test]
fn integration_failure_notifies_named_role_lists_unsynced_records_and_rerun_recovers_health() {
    let mut books = books();
    let monday = NaiveDateTime::parse_from_str("2026-11-23 23:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let tuesday =
        NaiveDateTime::parse_from_str("2026-11-24 23:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let wednesday =
        NaiveDateTime::parse_from_str("2026-11-25 09:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    books.db.set_clock(fixed_utc(monday));

    let owner = new_ulid(&books.db).unwrap();
    let manager = new_ulid(&books.db).unwrap();
    let inactive_manager = new_ulid(&books.db).unwrap();
    let tech = new_ulid(&books.db).unwrap();
    let front_desk = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &owner, "Practice Owner", "own");
    insert_user_with_template(&books.db, &manager, "Active Manager", "om");
    insert_user_with_template(&books.db, &inactive_manager, "Deactivated Manager", "om");
    insert_user_with_template(&books.db, &tech, "IT Advisor", "it");
    insert_user_with_template(&books.db, &front_desk, "Front Desk", "fd");

    access::deactivate_user(&books.db, &req(&owner, "deact-om"), &inactive_manager).unwrap();

    let integration_id = register_integration(
        &books.db,
        PRAKARI_PRACTICE,
        "Analytics nightly feed",
        IntegrationKind::Analytics,
        "Office manager",
        Some(monday),
    )
    .unwrap();

    books.db.set_clock(fixed_utc(tuesday));
    let recorded = record_sync_failure(
        &books.db,
        &integration_id,
        "Upstream timeout on Tuesday nightly run",
        &[
            ("appointment", "appt-tue-1"),
            ("production_day", "2026-11-24"),
        ],
    )
    .unwrap();
    assert_eq!(recorded.failed_record_ids.len(), 2);
    assert_eq!(recorded.notified_user_ids, vec![manager.clone()]);

    let notified_kinds: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare("SELECT user_id, kind, message FROM notification WHERE integration_id = ?1")
        .unwrap()
        .query_map([&integration_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(notified_kinds.len(), 1);
    assert_eq!(notified_kinds[0].0, manager);
    assert_eq!(
        notified_kinds[0].1,
        NotificationKind::IntegrationFailure.as_str()
    );
    assert!(
        notified_kinds[0]
            .2
            .as_deref()
            .unwrap()
            .contains("Upstream timeout on Tuesday nightly run")
    );

    let denied = integrations::list_integrations(
        &books.db,
        &Reader {
            user_id: &front_desk,
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));

    let items = integrations::list_integrations(&books.db, &Reader { user_id: &tech }).unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.status, IntegrationStatus::Failing);
    assert_eq!(item.last_success_at, Some(monday));
    assert_eq!(item.last_failure_at, Some(tuesday));
    assert_eq!(item.alert_role_name, "Office manager");
    assert_eq!(item.active_alerts.len(), 1);
    assert_eq!(item.active_alerts[0].user_name, "Active Manager");
    assert_eq!(item.unsynced_records.len(), 2);
    let entity_ids: BTreeSet<&str> = item
        .unsynced_records
        .iter()
        .map(|rec| rec.entity_id.as_str())
        .collect();
    assert_eq!(entity_ids, BTreeSet::from(["appt-tue-1", "2026-11-24"]));

    books.db.set_clock(fixed_utc(wednesday));
    let paused = pause_integration(&books.db, &req(&owner, "pause-int"), &integration_id).unwrap();
    assert_eq!(paused, IntegrationStatus::Paused);
    let refused_while_paused =
        rerun_unsynced_records(&books.db, &req(&owner, "rerun-paused"), &integration_id);
    assert!(matches!(
        refused_while_paused,
        Err(CommandError::Integration(IntegrationError::Lifecycle(
            IntegrationRefusal::IntegrationPaused
        )))
    ));

    let resumed =
        resume_integration(&books.db, &req(&owner, "resume-int"), &integration_id).unwrap();
    assert_eq!(resumed, IntegrationStatus::Healthy);

    let rerun =
        rerun_unsynced_records(&books.db, &req(&owner, "rerun-now"), &integration_id).unwrap();
    assert_eq!(rerun.rerun_count, 2);
    assert_eq!(rerun.status, IntegrationStatus::Healthy);
    assert_eq!(rerun.last_success_at, wednesday);

    let after = integrations::list_integrations(&books.db, &Reader { user_id: &owner }).unwrap();
    assert_eq!(after[0].status, IntegrationStatus::Healthy);
    assert_eq!(after[0].last_success_at, Some(wednesday));
    assert!(after[0].unsynced_records.is_empty());
    assert!(after[0].active_alerts.is_empty());

    let audited_action: String = books
        .db
        .conn()
        .query_row(
            "SELECT action FROM audit_event WHERE action = 'rerun_integration_sync' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited_action, "rerun_integration_sync");
}

#[test]
fn chart_document_file_refuses_cross_chart_ownership_and_tampered_checksum() {
    let mut books = books();
    let share_dir = unique_temp_dir("prakari-cross-chart-share");
    fs::create_dir_all(&*share_dir).unwrap();
    books.db.set_share_root(share_dir.to_path_buf());

    let clinician = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &clinician, "Dr. Cross", "dds");
    let front_desk = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &front_desk, "Front Desk", "fd");

    let other_person = patients::create_person(
        &books.db,
        &req(&front_desk, "other-person"),
        &NewPerson {
            first_name: "Other",
            last_name: "Patient",
            birth_date: NaiveDate::from_ymd_opt(1990, 5, 10),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let other_patient = patients::create_patient(
        &books.db,
        &req(&front_desk, "other-patient"),
        &NewPatient {
            person_id: &other_person,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let other_chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&other_patient],
            |row| row.get(0),
        )
        .unwrap();

    let dicom = dicom_bytes();
    let ingested = imaging_bridge::ingest_image(
        &books.db,
        &req(&clinician, "ingest-own-cbct"),
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Cbct,
            acquired_on: Some(NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()),
            provider_id: Some(PRAKARI_PROVIDER),
            procedure_id: None,
            file_name: "cross-check-14.dcm",
            bytes: &dicom,
        },
    )
    .unwrap();
    assert_eq!(ingested.media_type, "application/dicom");

    let reader = Reader {
        user_id: &clinician,
    };
    let wrong_chart =
        documents::chart_document_file(&books.db, &reader, &other_chart_id, &ingested.document_id);
    assert!(matches!(
        wrong_chart,
        Err(CommandError::Document(DocumentError::UnknownDocument))
    ));

    let own_file =
        documents::chart_document_file(&books.db, &reader, &books.chart_id, &ingested.document_id)
            .unwrap();
    assert_eq!(own_file.bytes, dicom);

    let disk_path = share_dir.join(&ingested.relative_path);
    let mut tampered = dicom;
    tampered[0] ^= 0xFF;
    fs::write(&disk_path, &tampered).unwrap();

    let mismatch =
        documents::chart_document_file(&books.db, &reader, &books.chart_id, &ingested.document_id);
    assert!(matches!(
        mismatch,
        Err(CommandError::Document(
            DocumentError::ChecksumMismatch { .. }
        ))
    ));
}

#[test]
fn office_scoped_api_client_restricts_reads_and_writes_to_bound_office() {
    let mut books = books();
    let start = NaiveDateTime::parse_from_str("2026-11-24 09:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    books.db.set_clock(fixed_utc(start));

    insert_prakari_chicago_office(&books.db);
    insert_prakari_provider(&books.db, PRAKARI_OTHER_PROVIDER);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_OTHER_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2026-01-01",
        None,
    );

    let owner = new_ulid(&books.db).unwrap();
    let front_desk = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &owner, "Owner", "own");
    insert_user_with_template(&books.db, &front_desk, "FD", "fd");

    let chicago_person = patients::create_person(
        &books.db,
        &req(&front_desk, "chi-person"),
        &NewPerson {
            first_name: "Chicago",
            last_name: "Patient",
            birth_date: NaiveDate::from_ymd_opt(1988, 2, 14),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let chicago_patient = patients::create_patient(
        &books.db,
        &req(&front_desk, "chi-patient"),
        &NewPatient {
            person_id: &chicago_person,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_CHICAGO_OFFICE,
        },
    )
    .unwrap();
    patients::set_responsible_party(
        &books.db,
        &req(&front_desk, "chi-resp"),
        &NewResponsibleParty {
            patient_id: &chicago_patient,
            person_id: &chicago_person,
            effective_from: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        },
    )
    .unwrap();
    let chicago_chart: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&chicago_patient],
            |row| row.get(0),
        )
        .unwrap();

    let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
    let proc_code_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM procedurecode ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let home_proc = clinical::complete_procedure(
        &books.db,
        &req(PRAKARI_ACTOR, "home-proc"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            office_id: PRAKARI_OFFICE,
            provider_id: PRAKARI_PROVIDER,
            procedure_code_id: &proc_code_id,
            service_date: day,
            target: AnatomicalTargetInput {
                region_kind: None,
                tooth: Some("14"),
                surfaces: None,
                region: None,
                numbering_system: Some("universal"),
            },
            material: None,
            alloy: None,
            plan_item_id: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    charges::post_charge(
        &books.db,
        &req(PRAKARI_ACTOR, "home-chg"),
        &home_proc.procedure_id,
    )
    .unwrap();

    let chi_proc = clinical::complete_procedure(
        &books.db,
        &req(PRAKARI_ACTOR, "chi-proc"),
        &CompletedProcedure {
            chart_id: &chicago_chart,
            office_id: PRAKARI_CHICAGO_OFFICE,
            provider_id: PRAKARI_OTHER_PROVIDER,
            procedure_code_id: &proc_code_id,
            service_date: day,
            target: AnatomicalTargetInput {
                region_kind: None,
                tooth: Some("19"),
                surfaces: None,
                region: None,
                numbering_system: Some("universal"),
            },
            material: None,
            alloy: None,
            plan_item_id: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    charges::post_charge(
        &books.db,
        &req(PRAKARI_ACTOR, "chi-chg"),
        &chi_proc.procedure_id,
    )
    .unwrap();

    let admin_client = create_api_client(
        &books.db,
        &req(&owner, "create-all-offices"),
        &NewApiClient {
            name: "All Offices Seeder",
            scopes: &["schedule.book"],
            office_id: None,
            acting_user_id: None,
            rate_limit_per_minute: Some(60),
            sandbox: false,
        },
    )
    .unwrap();
    let admin_auth = authenticate_api_client(
        &books.db,
        admin_client.token.as_deref().unwrap(),
        "POST",
        "/api/v1/appointments",
    )
    .unwrap();
    let home_appt = v1_book_appointment(
        &books.db,
        &admin_auth,
        "seed-home-appt",
        "h1",
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: LocalRange {
                starts_local: Some("2026-11-24T10:00:00"),
                ends_local: Some("2026-11-24T10:30:00"),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    let _chi_appt = v1_book_appointment(
        &books.db,
        &admin_auth,
        "seed-chi-appt",
        "h2",
        &NewAppointment {
            patient_id: &chicago_patient,
            office_id: PRAKARI_CHICAGO_OFFICE,
            visit: LocalRange {
                starts_local: Some("2026-11-24T11:00:00"),
                ends_local: Some("2026-11-24T11:30:00"),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let scoped = create_api_client(
        &books.db,
        &req(&owner, "create-home-scoped"),
        &NewApiClient {
            name: "Home Office Only",
            scopes: &[
                "report.production",
                "schedule.view",
                "schedule.book",
                "money.receive",
            ],
            office_id: Some(PRAKARI_OFFICE),
            acting_user_id: None,
            rate_limit_per_minute: Some(60),
            sandbox: false,
        },
    )
    .unwrap();
    let scoped_auth = authenticate_api_client(
        &books.db,
        scoped.token.as_deref().unwrap(),
        "GET",
        "/api/v1/production",
    )
    .unwrap();

    assert!(matches!(
        v1_read_production(
            &books.db,
            &scoped_auth,
            day,
            day,
            Some(PRAKARI_CHICAGO_OFFICE)
        ),
        Err(ApiClientOpError::Forbidden(Permission::ReportProduction))
    ));
    assert!(matches!(
        v1_read_appointments(
            &books.db,
            &scoped_auth,
            day,
            day,
            Some(PRAKARI_CHICAGO_OFFICE)
        ),
        Err(ApiClientOpError::Forbidden(Permission::ScheduleView))
    ));

    let default_prod = v1_read_production(&books.db, &scoped_auth, day, day, None).unwrap();
    assert_eq!(default_prod.len(), 1);
    assert_eq!(
        default_prod[0].provider_id.as_deref(),
        Some(PRAKARI_PROVIDER)
    );
    assert!(default_prod[0].gross_cents > 0);

    let default_appts = v1_read_appointments(&books.db, &scoped_auth, day, day, None).unwrap();
    assert_eq!(default_appts.len(), 1);
    assert_eq!(default_appts[0].id, home_appt);
    assert_eq!(default_appts[0].office_id, PRAKARI_OFFICE);

    let denied_book = v1_book_appointment(
        &books.db,
        &scoped_auth,
        "scoped-book-chi",
        "h3",
        &NewAppointment {
            patient_id: &chicago_patient,
            office_id: PRAKARI_CHICAGO_OFFICE,
            visit: LocalRange {
                starts_local: Some("2026-11-24T14:00:00"),
                ends_local: Some("2026-11-24T14:30:00"),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    );
    assert!(matches!(
        denied_book,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));

    let denied_payment = v1_take_payment(
        &books.db,
        &scoped_auth,
        "scoped-pay-chi",
        "h4",
        &NewPayment {
            patient_id: &chicago_patient,
            tender: Tender::Card,
            amount_cents: 5_000,
            source: None,
            allocations: None,
        },
    );
    assert!(matches!(
        denied_payment,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));
}

#[test]
fn imaging_bridge_refuses_drop_traversal_symlinks_and_preexisting_target_files() {
    let mut books = books();
    let share_dir = unique_temp_dir("prakari-bridge-contain-share");
    let drop_dir = unique_temp_dir("prakari-bridge-contain-drop");
    let outside_dir = unique_temp_dir("prakari-bridge-contain-outside");
    let traversal_drop = unique_temp_dir("prakari-bridge-traversal-drop");
    fs::create_dir_all(&*share_dir).unwrap();
    fs::create_dir_all(&*drop_dir).unwrap();
    fs::create_dir_all(&*outside_dir).unwrap();
    fs::create_dir_all(&*traversal_drop).unwrap();
    books.db.set_share_root(share_dir.to_path_buf());

    let clinician = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &clinician, "Dr. Bridge", "dds");
    let owner = new_ulid(&books.db).unwrap();
    insert_user_with_template(&books.db, &owner, "Owner", "own");

    let imaging_int_id = register_integration(
        &books.db,
        PRAKARI_PRACTICE,
        "Imaging bridge",
        IntegrationKind::Imaging,
        "Owner",
        None,
    )
    .unwrap();
    let fail_res = record_sync_failure(
        &books.db,
        &imaging_int_id,
        "Imaging bridge paused by sensor timeout",
        &[("document", "pending-1")],
    )
    .unwrap();
    assert_eq!(fail_res.notified_user_ids, vec![owner.clone()]);

    let secret_file = outside_dir.join("secret.png");
    fs::write(&secret_file, PNG_BYTES).unwrap();

    fs::write(
        traversal_drop.join("bad.json"),
        format!(
            "{{\"chart_id\":\"{}\",\"tooth\":\"14\",\"kind\":\"radiograph\",\"file_name\":\"../secret.png\"}}",
            books.chart_id
        ),
    )
    .unwrap();
    let traversal_err = imaging_bridge::sync_imaging_drop(
        &books.db,
        &req(&clinician, "drop-traversal"),
        &traversal_drop,
    );
    assert!(matches!(
        traversal_err,
        Err(CommandError::ImagingBridge(
            ImagingBridgeError::InvalidFileName
        ))
    ));

    let escaped_link = drop_dir.join("linked.png");
    symlink(&secret_file, &escaped_link).unwrap();
    fs::write(
        drop_dir.join("linked.png.json"),
        format!(
            "{{\"chart_id\":\"{}\",\"tooth\":\"14\",\"kind\":\"radiograph\",\"file_name\":\"linked.png\"}}",
            books.chart_id
        ),
    )
    .unwrap();
    let symlink_drop_err =
        imaging_bridge::sync_imaging_drop(&books.db, &req(&clinician, "drop-symlink"), &drop_dir);
    assert!(matches!(
        symlink_drop_err,
        Err(CommandError::ImagingBridge(ImagingBridgeError::Document(
            DocumentError::PathOutsideChartFolder
        )))
    ));

    let chart_folder = share_dir.join(&books.chart_id);
    fs::create_dir_all(&chart_folder).unwrap();
    let dangling_target = outside_dir.join("never-created.png");
    symlink(&dangling_target, chart_folder.join("dangling.png")).unwrap();
    let dangling_err = imaging_bridge::ingest_image(
        &books.db,
        &req(&clinician, "ingest-dangling"),
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: None,
            provider_id: None,
            procedure_id: None,
            file_name: "dangling.png",
            bytes: PNG_BYTES,
        },
    );
    assert!(matches!(
        dangling_err,
        Err(CommandError::ImagingBridge(ImagingBridgeError::Document(
            DocumentError::PathOutsideChartFolder
        )))
    ));
    assert!(!dangling_target.exists());

    let existing_path = chart_folder.join("existing.png");
    fs::write(&existing_path, b"original-bytes").unwrap();
    let exists_err = imaging_bridge::ingest_image(
        &books.db,
        &req(&clinician, "ingest-existing"),
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: None,
            provider_id: None,
            procedure_id: None,
            file_name: "existing.png",
            bytes: PNG_BYTES,
        },
    );
    assert!(matches!(
        exists_err,
        Err(CommandError::ImagingBridge(ImagingBridgeError::Io(
            io::ErrorKind::AlreadyExists
        )))
    ));
    assert_eq!(fs::read(&existing_path).unwrap(), b"original-bytes");

    imaging_bridge::ingest_image(
        &books.db,
        &req(&clinician, "ingest-recovers-imaging"),
        &BridgeImageInput {
            chart_id: Some(&books.chart_id),
            patient_id: None,
            teeth: &["14"],
            kind: DocumentKind::Radiograph,
            acquired_on: None,
            provider_id: None,
            procedure_id: None,
            file_name: "clean-14.png",
            bytes: PNG_BYTES,
        },
    )
    .unwrap();
    let listed = integrations::list_integrations(&books.db, &Reader { user_id: &owner }).unwrap();
    let imaging = listed.iter().find(|i| i.id == imaging_int_id).unwrap();
    assert_eq!(imaging.status, IntegrationStatus::Healthy);
    assert!(imaging.active_alerts.is_empty());
}
