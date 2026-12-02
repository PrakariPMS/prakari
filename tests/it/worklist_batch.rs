use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::communication::{self, CommunicationChannel, CommunicationPreferenceInput};
use prakari::demo::{self, DEMO_OFFICE_ID, DEMO_USER_ID, EVERY_WEEKDAY};
use prakari::messaging::{
    self, ConsentSource, ConsentStatus, MessagingChannel, MessagingPurpose, NewMessagingConsent,
};
use prakari::outreach::{self, ContactOutcome, ContactPurpose, OutreachReason};
use prakari::permissions::Permission;
use prakari::saved_worklists::{self, NewSavedWorklist, SavedWorklistFilters, SortDir};
use prakari::tasks::TaskPriority;
use prakari::worklist_batch::{
    self, BatchActionSpec, BatchSkipReason, DEFAULT_MAX_BATCH_SIZE, WorklistBatchError,
    WorklistBatchExecuteRequest, WorklistBatchPreviewRequest, WorklistBatchRefusal,
    WorklistBatchTarget,
};

use crate::common::prakari_db;

#[test]
fn worklist_batch_schema_checks_indexes_and_immutability_hold() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let practice_id: String = db
        .conn()
        .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let cmd_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    for index in [
        "worklist_batch_policy_updated_by",
        "worklist_batch_policy_command",
        "worklist_batch_run_practice",
        "worklist_batch_run_executed_by",
        "worklist_batch_run_command",
    ] {
        let found: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(found, 1, "missing index {index}");
    }

    let bad_cap = db.conn().execute(
        "INSERT INTO worklist_batch_policy (practice_id, max_batch_size, updated_at, updated_by, command_id) \
         VALUES (?1, 0, '2026-01-01T00:00:00Z', ?2, ?3)",
        rusqlite::params![practice_id, owner_id, cmd_id],
    );
    assert!(bad_cap.is_err());

    db.conn()
        .execute(
            "INSERT INTO worklist_batch_run (id, practice_id, action_kind, preview_hash, summary_json, executed_by, executed_at, command_id) \
             VALUES ('01WBRUNIMM0000000000000000', ?1, 'record_outreach', 'abc', '{}', ?2, '2026-01-01T00:00:00Z', ?3)",
            rusqlite::params![practice_id, owner_id, cmd_id],
        )
        .unwrap();
    assert!(
        db.conn()
            .execute(
                "UPDATE worklist_batch_run SET preview_hash = 'xyz' WHERE id = '01WBRUNIMM0000000000000000'",
                []
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "DELETE FROM worklist_batch_run WHERE id = '01WBRUNIMM0000000000000000'",
                []
            )
            .is_err()
    );
}

#[test]
fn worklist_batch_enforces_cap_preview_hash_consent_exclusions_and_idempotent_execution() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let fd_reader = Reader {
        user_id: DEMO_USER_ID,
    };

    let default_policy = worklist_batch::worklist_batch_policy(&db, &fd_reader).unwrap();
    assert_eq!(default_policy.max_batch_size, DEFAULT_MAX_BATCH_SIZE);

    let non_admin_policy = worklist_batch::set_worklist_batch_policy(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-cap-fd-denied",
            request_hash: "hc0",
        },
        10,
    );
    assert!(matches!(
        non_admin_policy,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));

    let saved = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-create-wl",
            request_hash: "hw1",
        },
        &NewSavedWorklist {
            name: "Unconfirmed Batch Target",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters {
                office_id: Some(DEMO_OFFICE_ID.to_string()),
                ..SavedWorklistFilters::default()
            },
            columns: &[],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: true,
        },
    )
    .unwrap();

    let outreach_action = BatchActionSpec::RecordOutreach {
        purpose: ContactPurpose::Recall,
        outcome: ContactOutcome::LeftMessage,
    };
    let initial_preview = worklist_batch::preview_worklist_batch(
        &db,
        &fd_reader,
        &WorklistBatchPreviewRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
        },
    )
    .unwrap();
    assert!(
        initial_preview.eligible_count >= 3,
        "expected at least 3 eligible unconfirmed patients"
    );
    assert!(!initial_preview.exceeds_cap);

    let first_patient_id = initial_preview.eligible[0].patient_id.clone().unwrap();
    let second_patient_id = initial_preview.eligible[1].patient_id.clone().unwrap();
    let third_patient_id = initial_preview.eligible[2].patient_id.clone().unwrap();

    outreach::set_outreach_stop(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-stop-first",
            request_hash: "hs1",
        },
        &first_patient_id,
        Some(OutreachReason::DoNotContact),
    )
    .unwrap();

    let stale_exec = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-stale-hash",
            request_hash: "hstale",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
            preview_hash: initial_preview.preview_hash.clone(),
        },
    );
    assert!(matches!(
        stale_exec,
        Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::PreviewHashMismatch
        )))
    ));

    let tight_policy = worklist_batch::set_worklist_batch_policy(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "wb-cap-1",
            request_hash: "hc1",
        },
        1,
    )
    .unwrap();
    assert_eq!(tight_policy.max_batch_size, 1);

    let capped_preview = worklist_batch::preview_worklist_batch(
        &db,
        &fd_reader,
        &WorklistBatchPreviewRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
        },
    )
    .unwrap();
    assert!(capped_preview.exceeds_cap);
    assert_eq!(capped_preview.skipped_outreach_stop, 1);
    assert!(capped_preview.skipped.iter().any(|row| {
        row.patient_id.as_deref() == Some(first_patient_id.as_str())
            && row.reason == BatchSkipReason::OutreachStop
    }));

    let contacts_before: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM recall_contact", [], |row| row.get(0))
        .unwrap();
    let cap_refused = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-cap-refused",
            request_hash: "hcap",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
            preview_hash: capped_preview.preview_hash.clone(),
        },
    );
    assert!(matches!(
        cap_refused,
        Err(CommandError::WorklistBatch(WorklistBatchError::Refused(
            WorklistBatchRefusal::ExceedsBatchCap { .. }
        )))
    ));
    let contacts_after_refusal: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM recall_contact", [], |row| row.get(0))
        .unwrap();
    assert_eq!(contacts_after_refusal, contacts_before);

    worklist_batch::set_worklist_batch_policy(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "wb-cap-50",
            request_hash: "hc50",
        },
        50,
    )
    .unwrap();

    let ready_preview = worklist_batch::preview_worklist_batch(
        &db,
        &fd_reader,
        &WorklistBatchPreviewRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
        },
    )
    .unwrap();
    assert!(!ready_preview.exceeds_cap);

    let executed = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-exec-outreach-1",
            request_hash: "he1",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action.clone(),
            preview_hash: ready_preview.preview_hash.clone(),
        },
    )
    .unwrap();
    assert_eq!(executed.succeeded, ready_preview.eligible_count);
    assert_eq!(executed.skipped_outreach_stop, 1);
    assert_eq!(executed.failed, 0);

    let contacts_after_exec: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM recall_contact", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        contacts_after_exec,
        contacts_before + ready_preview.eligible_count as i64
    );

    let replayed = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-exec-outreach-1",
            request_hash: "he1",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: outreach_action,
            preview_hash: ready_preview.preview_hash.clone(),
        },
    )
    .unwrap();
    assert_eq!(replayed.batch_run_id, executed.batch_run_id);
    assert_eq!(replayed.created_ids, executed.created_ids);
    let contacts_after_replay: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM recall_contact", [], |row| row.get(0))
        .unwrap();
    assert_eq!(contacts_after_replay, contacts_after_exec);

    let second_person_id: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&second_patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let third_person_id: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&third_patient_id],
            |row| row.get(0),
        )
        .unwrap();

    db.conn()
        .execute(
            "UPDATE person SET mobile_phone = '5550199200' WHERE id = ?1",
            [&second_person_id],
        )
        .unwrap();
    communication::set_communication_preference(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-pref-sms-2",
            request_hash: "hpref2",
        },
        &second_patient_id,
        CommunicationPreferenceInput {
            preferred_channel: CommunicationChannel::Text,
            allow_voicemail: true,
        },
    )
    .unwrap();
    messaging::record_messaging_consent(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-consent-grant-2",
            request_hash: "hcg2",
        },
        &NewMessagingConsent {
            person_id: &second_person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    messaging::record_messaging_consent(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-consent-grant-3",
            request_hash: "hcg3",
        },
        &NewMessagingConsent {
            person_id: &third_person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::WebForm,
        },
    )
    .unwrap();
    messaging::record_messaging_consent(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-consent-revoke-3",
            request_hash: "hcr3",
        },
        &NewMessagingConsent {
            person_id: &third_person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Revoked,
            source: ConsentSource::SmsReply,
        },
    )
    .unwrap();

    let msg_action = BatchActionSpec::QueueMessage {
        channel: MessagingChannel::Sms,
        purpose: MessagingPurpose::AppointmentReminders,
        payload: "Reminder: please confirm your upcoming visit.".to_string(),
    };
    let msg_preview = worklist_batch::preview_worklist_batch(
        &db,
        &fd_reader,
        &WorklistBatchPreviewRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: msg_action.clone(),
        },
    )
    .unwrap();
    assert!(
        msg_preview
            .eligible
            .iter()
            .any(|row| row.patient_id.as_deref() == Some(second_patient_id.as_str())),
        "second={second_patient_id} skipped={:?}",
        msg_preview.skipped
    );
    assert!(msg_preview.skipped.iter().any(|row| {
        row.patient_id.as_deref() == Some(third_patient_id.as_str())
            && row.reason == BatchSkipReason::ConsentRevoked
    }));
    assert!(msg_preview.skipped_consent >= 1);

    let outbox_before: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM outbox_message", [], |row| row.get(0))
        .unwrap();
    let msg_exec = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-exec-msg-1",
            request_hash: "hm1",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::Saved {
                worklist_id: saved.id.clone(),
            },
            action: msg_action,
            preview_hash: msg_preview.preview_hash.clone(),
        },
    )
    .unwrap();
    assert_eq!(msg_exec.succeeded, msg_preview.eligible_count);
    let outbox_after: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM outbox_message", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        outbox_after,
        outbox_before + msg_preview.eligible_count as i64
    );

    let task_action = BatchActionSpec::CreateStaffTask {
        title: "Confirm upcoming appointment".to_string(),
        notes: Some("Created from batch worklist".to_string()),
        priority: TaskPriority::Important,
        assigned_user_id: Some(DEMO_USER_ID.to_string()),
        assigned_role_id: None,
        due_on: None,
        office_id: Some(DEMO_OFFICE_ID.to_string()),
    };
    let task_preview = worklist_batch::preview_worklist_batch(
        &db,
        &fd_reader,
        &WorklistBatchPreviewRequest {
            target: WorklistBatchTarget::BuiltIn {
                report_name: "unconfirmed".to_string(),
                filters: Box::new(SavedWorklistFilters {
                    office_id: Some(DEMO_OFFICE_ID.to_string()),
                    ..SavedWorklistFilters::default()
                }),
            },
            action: task_action.clone(),
        },
    )
    .unwrap();
    assert!(!task_preview.eligible.is_empty());

    let tasks_before: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM staff_task", [], |row| row.get(0))
        .unwrap();
    let task_exec = worklist_batch::execute_worklist_batch(
        &db,
        &CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "wb-exec-task-1",
            request_hash: "ht1",
        },
        &WorklistBatchExecuteRequest {
            target: WorklistBatchTarget::BuiltIn {
                report_name: "unconfirmed".to_string(),
                filters: Box::new(SavedWorklistFilters {
                    office_id: Some(DEMO_OFFICE_ID.to_string()),
                    ..SavedWorklistFilters::default()
                }),
            },
            action: task_action,
            preview_hash: task_preview.preview_hash,
        },
    )
    .unwrap();
    assert_eq!(task_exec.succeeded, task_preview.eligible_count);
    let tasks_after: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM staff_task", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        tasks_after,
        tasks_before + task_preview.eligible_count as i64
    );
}
