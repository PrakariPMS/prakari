use std::collections::BTreeSet;

use chrono::{FixedOffset, TimeZone};
use prakari::access_review::{self, AdjustmentKind, ReviewMonth};
use prakari::charges;
use prakari::claims;
use prakari::commands::{CommandError, Reader};
use prakari::day_book;
use prakari::db::{Clock, Db};
use prakari::local_time::LocalRange;
use prakari::messaging::{
    self, ConsentSource, ConsentStatus, MessagingChannel, MessagingPurpose, NewMessagingConsent,
};
use prakari::permissions::Permission;
use prakari::receipts::{self, LedgerRowKind, RowAction, Tender};
use prakari::registration::{self, CoverageOrdinal, NewCoverage, SubscriberRelationship};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use prakari::schedule::{
    self, BookingError, CancelReason, NewAppointment, ResourceSegment, VisitAction,
};
use prakari::waitlist_policy::{
    self, AppointmentDepositEvent, AppointmentDepositState, NewWaitlistEntry, PracticePolicies,
    WaitlistEntryEvent, WaitlistEntryState, WaitlistOfferEvent, WaitlistOfferState,
    WaitlistPolicyError, WaitlistPriority, deposit_allowed_actions, deposit_transition,
    waitlist_entry_allowed_actions, waitlist_entry_transition, waitlist_offer_allowed_actions,
    waitlist_offer_transition,
};
use rusqlite::params;

use crate::common::{
    self, PRACTICE_SCHEDULE, PRAKARI_ACTOR, PRAKARI_CHICAGO_OFFICE, PRAKARI_OFFICE,
    PRAKARI_PRACTICE, READER, WeeklyRule, assign_template, books, complete_on, count, date,
    execute, insert_code, insert_fee, insert_prakari_availability_rule,
    insert_prakari_chicago_office, insert_prakari_operatory, insert_prakari_provider,
    insert_prakari_provider_office, insert_user_with_template, make_dentist, new_patient,
    office_chart, request, request_by, unbalanced_entries,
};

fn table_indexed_first_columns(db: &Db, table: &str) -> BTreeSet<String> {
    let mut list = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let index_names: Vec<String> = list
        .query_map([table], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut columns = BTreeSet::new();
    for name in index_names {
        let mut info = db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) WHERE seqno = 0")
            .unwrap();
        let first_cols: Vec<String> = info
            .query_map([name], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        columns.extend(first_cols);
    }
    columns
}

fn open_provider_and_chair(db: &Db, office_id: &str, operatory_id: &str, provider_id: &str) {
    insert_prakari_provider(db, provider_id);
    make_dentist(db, provider_id);
    insert_prakari_provider_office(db, provider_id, office_id, "2020-01-01", None);
    for weekday in 0..=6 {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id,
                operatory_id: Some(operatory_id),
                provider_id: None,
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id,
                operatory_id: None,
                provider_id: Some(provider_id),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
}

fn book_slot(
    db: &Db,
    key: &str,
    patient_id: &str,
    operatory_id: &str,
    provider_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> String {
    let visit = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let req = request(key, key);
    schedule::book_appointment(
        db,
        &req,
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: provider_id,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn waitlist_late_fee_and_deposit_schema_enforces_checks_unique_indexes_and_fk_indexes() {
    let books = books();
    let db = &books.db;

    let entry_cols = table_indexed_first_columns(db, "waitlist_entry");
    for col in [
        "office_id",
        "patient_id",
        "chart_id",
        "provider_id",
        "appointment_type_id",
        "added_by",
        "booked_appointment_id",
        "command_id",
    ] {
        assert!(
            entry_cols.contains(col),
            "waitlist_entry missing FK index on {col}: {entry_cols:?}"
        );
    }

    let offer_cols = table_indexed_first_columns(db, "waitlist_offer");
    for col in [
        "waitlist_entry_id",
        "source_appointment_id",
        "office_id",
        "operatory_id",
        "provider_id",
        "booked_appointment_id",
        "command_id",
    ] {
        assert!(
            offer_cols.contains(col),
            "waitlist_offer missing FK index on {col}: {offer_cols:?}"
        );
    }

    let fee_cols = table_indexed_first_columns(db, "late_cancel_fee");
    for col in [
        "appointment_id",
        "patient_id",
        "office_id",
        "journal_entry_id",
        "waived_by",
        "waive_journal_entry_id",
        "command_id",
    ] {
        assert!(
            fee_cols.contains(col),
            "late_cancel_fee missing FK index on {col}: {fee_cols:?}"
        );
    }

    let dep_cols = table_indexed_first_columns(db, "appointment_deposit");
    for col in [
        "appointment_id",
        "patient_id",
        "office_id",
        "receipt_id",
        "command_id",
    ] {
        assert!(
            dep_cols.contains(col),
            "appointment_deposit missing FK index on {col}: {dep_cols:?}"
        );
    }

    assert!(
        db.conn()
            .execute(
                "UPDATE practice SET late_cancel_hours = -1 WHERE id = ?1",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "UPDATE practice SET late_cancel_fee_cents = -1 WHERE id = ?1",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "UPDATE practice SET late_cancel_fee_code = '  ' WHERE id = ?1",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "UPDATE practice SET long_visit_threshold_minutes = 0 WHERE id = ?1",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "UPDATE practice SET long_visit_deposit_cents = -5 WHERE id = ?1",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );

    let cmd = "cmd-schema-test";
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'test', 'k-schema', 'h', 'ok', '2026-11-03T12:00:00.000Z')",
        params![cmd, PRAKARI_ACTOR],
    );

    assert!(
        db.conn()
            .execute(
                "INSERT INTO waitlist_entry (id, position, office_id, patient_id, chart_id, needed_minutes, priority, status, added_at, added_by, command_id) \
                 VALUES ('we-bad-min', 1, ?1, ?2, ?3, 0, 'normal', 'waiting', '2026-11-03T12:00:00.000Z', ?4, ?5)",
                params![PRAKARI_OFFICE, books.patient_id, books.chart_id, PRAKARI_ACTOR, cmd],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO waitlist_entry (id, position, office_id, patient_id, chart_id, needed_minutes, priority, status, added_at, added_by, command_id) \
                 VALUES ('we-bad-booked', 1, ?1, ?2, ?3, 60, 'normal', 'booked', '2026-11-03T12:00:00.000Z', ?4, ?5)",
                params![PRAKARI_OFFICE, books.patient_id, books.chart_id, PRAKARI_ACTOR, cmd],
            )
            .is_err()
    );

    insert_prakari_operatory(db, "op-schema", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-schema", "prov-schema");
    let source_appt = book_slot(
        db,
        "book-schema-src",
        &books.patient_id,
        "op-schema",
        "prov-schema",
        "2026-11-04T10:00:00",
        "2026-11-04T11:00:00",
    );
    let (p2, _) = new_patient(db, "p2-schema", "Bob", "Two");
    let c2 = office_chart(db, &p2);
    let booked1 = book_slot(
        db,
        "book-schema-1",
        &p2,
        "op-schema",
        "prov-schema",
        "2026-11-04T12:00:00",
        "2026-11-04T13:00:00",
    );
    let (p3, _) = new_patient(db, "p3-schema", "Cara", "Three");
    let c3 = office_chart(db, &p3);
    let booked2 = book_slot(
        db,
        "book-schema-2",
        &p3,
        "op-schema",
        "prov-schema",
        "2026-11-04T14:00:00",
        "2026-11-04T15:00:00",
    );

    execute(
        db,
        "INSERT INTO waitlist_entry (id, position, office_id, patient_id, chart_id, needed_minutes, priority, status, added_at, added_by, command_id) \
         VALUES ('we-1', 1, ?1, ?2, ?3, 60, 'normal', 'waiting', '2026-11-03T12:00:00.000Z', ?4, ?5)",
        params![PRAKARI_OFFICE, p2, c2, PRAKARI_ACTOR, cmd],
    );
    execute(
        db,
        "INSERT INTO waitlist_entry (id, position, office_id, patient_id, chart_id, needed_minutes, priority, status, added_at, added_by, command_id) \
         VALUES ('we-2', 2, ?1, ?2, ?3, 60, 'normal', 'waiting', '2026-11-03T12:00:00.000Z', ?4, ?5)",
        params![PRAKARI_OFFICE, p3, c3, PRAKARI_ACTOR, cmd],
    );

    execute(
        db,
        "INSERT INTO waitlist_offer (id, waitlist_entry_id, source_appointment_id, office_id, starts_local, ends_local, offer_order, status, offered_at, responded_at, booked_appointment_id, command_id) \
         VALUES ('wo-1', 'we-1', ?1, ?2, '2026-11-04T10:00:00', '2026-11-04T11:00:00', 1, 'accepted', '2026-11-03T12:00:00.000Z', '2026-11-03T12:05:00.000Z', ?3, ?4)",
        params![source_appt, PRAKARI_OFFICE, booked1, cmd],
    );
    let duplicate_accept = db.conn().execute(
        "INSERT INTO waitlist_offer (id, waitlist_entry_id, source_appointment_id, office_id, starts_local, ends_local, offer_order, status, offered_at, responded_at, booked_appointment_id, command_id) \
         VALUES ('wo-2', 'we-2', ?1, ?2, '2026-11-04T10:00:00', '2026-11-04T11:00:00', 2, 'accepted', '2026-11-03T12:00:00.000Z', '2026-11-03T12:06:00.000Z', ?3, ?4)",
        params![source_appt, PRAKARI_OFFICE, booked2, cmd],
    );
    assert!(
        duplicate_accept.is_err(),
        "waitlist_offer_one_accepted unique index must refuse a second accepted offer for the same cancelled slot"
    );

    assert!(
        db.conn()
            .execute(
                "INSERT INTO appointment_deposit (id, appointment_id, patient_id, office_id, required_cents, collected_cents, status, policy_notice, command_id) \
                 VALUES ('dep-bad', ?1, ?2, ?3, 20000, 5000, 'pending_deposit', 'Policy', ?4)",
                params![source_appt, books.patient_id, PRAKARI_OFFICE, cmd],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO appointment_deposit (id, appointment_id, patient_id, office_id, required_cents, collected_cents, status, policy_notice, command_id) \
                 VALUES ('dep-bad-held', ?1, ?2, ?3, 20000, 10000, 'held', 'Policy', ?4)",
                params![source_appt, books.patient_id, PRAKARI_OFFICE, cmd],
            )
            .is_err()
    );
}

#[test]
fn w4_04_cancelling_a_crown_seat_offers_matching_waitlist_patients_in_order_books_first_acceptor_and_prevents_double_offer()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
            .unwrap(),
    ));
    let db = &books.db;
    insert_prakari_operatory(db, "op-rao", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-rao", "dr-rao");
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-rao", "dr-lin");
    execute(
        db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = 'dr-rao'",
        [],
    );
    execute(
        db,
        "UPDATE provider SET name = 'Dr. Lin' WHERE id = 'dr-lin'",
        [],
    );

    let crown_seat = book_slot(
        db,
        "crown-seat-tomorrow",
        &books.patient_id,
        "op-rao",
        "dr-rao",
        "2026-11-04T10:00:00",
        "2026-11-04T11:00:00",
    );

    let (pat_a, person_a) = new_patient(db, "wl-pat-a", "Nadia", "First");
    let (pat_b, person_b) = new_patient(db, "wl-pat-b", "Owen", "Urgent");
    for (tag, person_id) in [("a", &person_a), ("b", &person_b)] {
        let key = format!("wl-consent-{tag}");
        messaging::record_messaging_consent(
            db,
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
    let (pat_c, _) = new_patient(db, "wl-pat-c", "Priya", "Third");
    let (pat_long, _) = new_patient(db, "wl-pat-long", "Quinn", "TooLong");
    let (pat_other_prov, _) = new_patient(db, "wl-pat-lin", "Rosa", "OtherDr");

    let entry_a = waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-a", "wl-a"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_a,
            provider_id: Some("dr-rao"),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Normal,
            notes: Some("Crown seat"),
        },
    )
    .unwrap();
    let entry_b = waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-b", "wl-b"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_b,
            provider_id: Some("dr-rao"),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Urgent,
            notes: Some("Broken temporary"),
        },
    )
    .unwrap();
    let entry_c = waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-c", "wl-c"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_c,
            provider_id: None,
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Normal,
            notes: None,
        },
    )
    .unwrap();
    waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-long", "wl-long"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_long,
            provider_id: Some("dr-rao"),
            appointment_type_id: None,
            needed_minutes: 90,
            priority: WaitlistPriority::Urgent,
            notes: None,
        },
    )
    .unwrap();
    waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-lin", "wl-lin"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_other_prov,
            provider_id: Some("dr-lin"),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Urgent,
            notes: None,
        },
    )
    .unwrap();

    schedule::cancel_appointment_for(
        db,
        &request("cancel-crown-seat", "cancel-crown-seat"),
        &crown_seat,
        CancelReason::ScheduleConflict,
    )
    .unwrap();

    let board = waitlist_policy::list_waitlist(db, &READER, PRAKARI_OFFICE).unwrap();
    assert_eq!(board.offers.len(), 3);
    assert_eq!(
        board
            .offers
            .iter()
            .map(|o| (
                o.offer_order,
                o.waitlist_entry_id.as_str(),
                o.status.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (1, entry_b.as_str(), "offered"),
            (2, entry_a.as_str(), "queued"),
            (3, entry_c.as_str(), "queued"),
        ],
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM outbox_message WHERE kind = 'waitlist_offer'"
        ),
        1
    );

    let queued_accept = waitlist_policy::accept_waitlist_offer(
        db,
        &request("accept-queued", "accept-queued"),
        &board.offers[1].id,
    );
    assert!(matches!(
        queued_accept,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::OfferNotOffered
        ))
    ));

    let declined = waitlist_policy::decline_waitlist_offer(
        db,
        &request("decline-1", "decline-1"),
        &board.offers[0].id,
    )
    .unwrap();
    assert_eq!(
        declined.next_offer_id.as_deref(),
        Some(board.offers[1].id.as_str())
    );

    let accepted = waitlist_policy::accept_waitlist_offer(
        db,
        &request("accept-2", "accept-2"),
        &board.offers[1].id,
    )
    .unwrap();
    assert_eq!(accepted.waitlist_entry_id, entry_a);

    let after = waitlist_policy::list_waitlist(db, &READER, PRAKARI_OFFICE).unwrap();
    assert!(
        !after.entries.iter().any(|e| e.id == entry_a),
        "accepted patient must be removed from active waiting list"
    );
    assert_eq!(
        after
            .offers
            .iter()
            .map(|o| (o.offer_order, o.status.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "declined"), (2, "accepted"), (3, "superseded")],
    );

    let double_accept = waitlist_policy::accept_waitlist_offer(
        db,
        &request("accept-3-after-filled", "accept-3-after-filled"),
        &board.offers[2].id,
    );
    assert!(matches!(
        double_accept,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::SlotAlreadyFilled
        ))
    ));

    let day = day_book::day_book(db, &READER, PRAKARI_OFFICE, date("2026-11-04")).unwrap();
    let booked_card = day
        .appointments
        .iter()
        .find(|card| card.appointment_id == accepted.appointment_id)
        .expect("booked waitlist appointment must appear on tomorrow's day book");
    assert_eq!(booked_card.patient_id, pat_a);
    assert_eq!(booked_card.operatory_id.as_deref(), Some("op-rao"));
    assert_eq!(booked_card.provider_segments[0].provider_id, "dr-rao");

    insert_prakari_chicago_office(db);
    let chicago_board =
        waitlist_policy::list_waitlist(db, &READER, PRAKARI_CHICAGO_OFFICE).unwrap();
    assert!(chicago_board.entries.is_empty());
    assert!(chicago_board.offers.is_empty());

    let audited_patients: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(DISTINCT patient_id) FROM audit_event \
             WHERE action = 'list_waitlist' AND outcome = 'success' AND patient_id IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited_patients, 5);
}

#[test]
fn w4_05_late_cancellation_within_24_hours_posts_patient_ledger_fee_not_billable_to_insurance_and_manager_waives_with_reason()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
            .unwrap(),
    ));
    let db = &books.db;
    insert_prakari_operatory(db, "op-late", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-late", "dr-late");

    waitlist_policy::set_practice_policies(
        db,
        &request("pol-late", "pol-late"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 7500,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 0,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();

    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES ('car-delta', ?1, 'Delta Dental')",
        [PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES ('plan-delta', ?1, 'car-delta', 'Delta PPO')",
        [PRAKARI_PRACTICE],
    );
    registration::add_coverage(
        db,
        &request("cov-late", "cov-late"),
        &NewCoverage {
            patient_id: &books.patient_id,
            insurance_plan_id: "plan-delta",
            subscriber_person_id: &books.person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some("MEM-405"),
            group_number: Some("GRP-405"),
            ordinal: CoverageOrdinal::Primary,
            effective_from: date("2026-01-01"),
            demote_existing_primary: false,
        },
    )
    .unwrap();

    let far_visit = book_slot(
        db,
        "far-visit",
        &books.patient_id,
        "op-late",
        "dr-late",
        "2026-11-05T15:00:00",
        "2026-11-05T16:30:00",
    );
    schedule::cancel_appointment(db, &request("cancel-far", "cancel-far"), &far_visit).unwrap();
    assert_eq!(count(db, "SELECT COUNT(*) FROM late_cancel_fee"), 0);

    let near_visit = book_slot(
        db,
        "near-visit-90m",
        &books.patient_id,
        "op-late",
        "dr-late",
        "2026-11-03T13:00:00",
        "2026-11-03T14:30:00",
    );
    let outcome = schedule::cancel_appointment_detail(
        db,
        &request("cancel-near", "cancel-near"),
        &near_visit,
        Some(CancelReason::Illness),
    )
    .unwrap();
    let fee_id = outcome
        .late_cancel_fee_id
        .expect("late cancellation inside 24h must post fee");
    assert_eq!(outcome.late_cancel_fee_cents, Some(7500));
    assert_eq!(unbalanced_entries(db), 0);

    let ledger = receipts::patient_ledger(db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 7500);
    assert_eq!(ledger.patient_due_cents, 7500);
    assert_eq!(ledger.insurance_pending_cents, 0);
    assert_eq!(ledger.insurance_estimate_cents, 0);
    let fee_row = ledger
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::LateCancelFee)
        .expect("ledger must include late cancellation fee row");
    assert_eq!(fee_row.code.as_deref(), Some("D9986"));
    assert_eq!(fee_row.amount_cents, 7500);
    assert_eq!(fee_row.late_cancel_fee_id.as_deref(), Some(fee_id.as_str()));
    assert!(
        fee_row
            .reason
            .as_deref()
            .is_some_and(|text| text.contains("4h notice") && text.contains("24h")),
        "note should state notice window: {:?}",
        fee_row.reason
    );
    assert!(fee_row.allowed_actions.contains(&RowAction::Waive));

    let patient_claims = claims::patient_claims(db, &READER, &books.patient_id).unwrap();
    assert!(patient_claims.claims.is_empty());
    assert!(
        patient_claims.unclaimed.is_empty(),
        "late cancellation fee must never be billable to insurance"
    );

    insert_user_with_template(db, "fd-user", "Front Desk Staff", "fd");
    let fd_denied = waitlist_policy::waive_late_cancel_fee(
        db,
        &request_by("fd-user", "waive-fd", "waive-fd"),
        &fee_id,
        "Trying to waive",
    );
    assert!(matches!(
        fd_denied,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyClosePeriod
        })
    ));
    let denied_rows: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = 'fd-user' AND action = 'waive_late_cancel_fee' \
               AND outcome = 'denied' AND permission = 'money.close_period'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 1);

    let blank_reason = waitlist_policy::waive_late_cancel_fee(
        db,
        &request("waive-blank", "waive-blank"),
        &fee_id,
        "   ",
    );
    assert!(matches!(
        blank_reason,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::BlankWaiveReason
        ))
    ));

    common::insert_user(db, "mgr-user", "Office Manager");
    assign_template(db, "mgr-user", "om", None);
    let waived = waitlist_policy::waive_late_cancel_fee(
        db,
        &request_by("mgr-user", "waive-mgr", "waive-mgr"),
        &fee_id,
        "Hospital emergency",
    )
    .unwrap();
    assert_eq!(waived.waive_reason.as_deref(), Some("Hospital emergency"));
    assert_eq!(waived.waived_by.as_deref(), Some("mgr-user"));
    assert!(waived.waived_at.is_some());
    assert_eq!(unbalanced_entries(db), 0);

    let ledger_after = receipts::patient_ledger(db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger_after.balance_cents, 0);
    assert_eq!(ledger_after.patient_due_cents, 0);
    let waiver_row = ledger_after
        .rows
        .iter()
        .find(|row| row.kind == LedgerRowKind::FeeWaiver)
        .expect("ledger must show fee waiver row");
    assert_eq!(waiver_row.code.as_deref(), Some("D9986"));
    assert_eq!(waiver_row.amount_cents, 7500);
    assert_eq!(waiver_row.reason.as_deref(), Some("Hospital emergency"));

    let rewaive = waitlist_policy::waive_late_cancel_fee(
        db,
        &request_by("mgr-user", "waive-again", "waive-again"),
        &fee_id,
        "Second try",
    );
    assert!(matches!(
        rewaive,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::FeeAlreadyWaived
        ))
    ));
}

#[test]
fn w4_06_long_appointment_requires_200_deposit_before_hold_states_policy_in_confirmation_and_applies_to_visit_balance()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
            .unwrap(),
    ));
    let db = &books.db;
    insert_prakari_operatory(db, "op-imp", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-imp", "dr-imp");

    waitlist_policy::set_practice_policies(
        db,
        &request("pol-dep", "pol-dep"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 0,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 20000,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();

    let two_hour_visit = book_slot(
        db,
        "visit-2h",
        &books.patient_id,
        "op-imp",
        "dr-imp",
        "2026-11-04T09:00:00",
        "2026-11-04T11:00:00",
    );
    schedule::confirm_appointment(db, &request("confirm-2h", "confirm-2h"), &two_hour_visit)
        .unwrap();

    let three_hour_visit = book_slot(
        db,
        "visit-3h-implant",
        &books.patient_id,
        "op-imp",
        "dr-imp",
        "2026-11-03T13:00:00",
        "2026-11-03T16:00:00",
    );

    let day_before = day_book::day_book(db, &READER, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let card_before = day_before
        .appointments
        .iter()
        .find(|card| card.appointment_id == three_hour_visit)
        .unwrap();
    let dep_before = card_before
        .deposit
        .as_ref()
        .expect("3-hour visit must require deposit");
    assert_eq!(dep_before.status, "pending_deposit");
    assert!(!dep_before.held);
    assert_eq!(dep_before.required_cents, 20000);
    assert!(!card_before.allowed_actions.contains(&VisitAction::Confirm));
    assert!(!card_before.allowed_actions.contains(&VisitAction::Arrive));

    let confirm_blocked = schedule::confirm_appointment(
        db,
        &request("confirm-before-dep", "confirm-before-dep"),
        &three_hour_visit,
    );
    assert!(matches!(
        confirm_blocked,
        Err(CommandError::Booking(BookingError::DepositRequired {
            required_cents: 20000
        }))
    ));
    insert_user_with_template(db, "fd-flow", "Front Desk Flow", "fd");
    let arrive_blocked = schedule::mark_arrived(
        db,
        &request_by("fd-flow", "arrive-before-dep", "arrive-before-dep"),
        &three_hour_visit,
    );
    assert!(matches!(
        arrive_blocked,
        Err(CommandError::Booking(BookingError::DepositRequired {
            required_cents: 20000
        }))
    ));

    let too_low = waitlist_policy::collect_appointment_deposit(
        db,
        &request("dep-low", "dep-low"),
        &three_hour_visit,
        15000,
        Tender::Card,
        None,
    );
    assert!(matches!(
        too_low,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::DepositAmountTooLow {
                required_cents: 20000
            }
        ))
    ));

    messaging::record_messaging_consent(
        db,
        &request("dep-consent", "dep-consent"),
        &NewMessagingConsent {
            person_id: &books.person_id,
            channel: MessagingChannel::Sms,
            purpose: MessagingPurpose::AppointmentReminders,
            status: ConsentStatus::Granted,
            source: ConsentSource::VerbalFrontDesk,
        },
    )
    .unwrap();
    let held = waitlist_policy::collect_appointment_deposit(
        db,
        &request("dep-collect", "dep-collect"),
        &three_hour_visit,
        20000,
        Tender::Card,
        None,
    )
    .unwrap();
    assert_eq!(held.status, "held");
    assert!(held.held);
    assert_eq!(held.collected_cents, 20000);
    assert!(held.receipt_id.is_some());
    assert!(
        held.confirmation_text
            .as_deref()
            .is_some_and(|text| text.contains("$200.00 deposit")
                && text.contains("2 hours")
                && text.contains("applied to your balance")),
        "confirmation must state deposit policy: {:?}",
        held.confirmation_text
    );

    let outbox_payload: String = db
        .conn()
        .query_row(
            "SELECT payload FROM outbox_message WHERE kind = 'appointment_confirmation' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(outbox_payload.contains("$200.00 deposit"));
    assert!(outbox_payload.contains("2 hours"));
    assert!(outbox_payload.contains("applied to your balance"));

    let day_held = day_book::day_book(db, &READER, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let card_held = day_held
        .appointments
        .iter()
        .find(|card| card.appointment_id == three_hour_visit)
        .unwrap();
    assert_eq!(card_held.confirmation, "confirmed");
    assert_eq!(card_held.deposit.as_ref().unwrap().status, "held");
    assert!(card_held.allowed_actions.contains(&VisitAction::Arrive));

    insert_code(db, "code-d6010", "D6010");
    insert_fee(db, PRACTICE_SCHEDULE, "code-d6010", Some(180000));
    let proc_id = complete_on(
        db,
        "comp-implant",
        &books.chart_id,
        "code-d6010",
        date("2026-11-03"),
    );
    charges::post_charge(db, &request("charge-implant", "charge-implant"), &proc_id).unwrap();

    let ledger_before_apply = receipts::patient_ledger(db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger_before_apply.balance_cents, 180000);
    assert_eq!(ledger_before_apply.credit_cents, 20000);
    assert_eq!(ledger_before_apply.applicable_credit_cents, 20000);

    let applied_cents = waitlist_policy::apply_appointment_deposit(
        db,
        &request("apply-dep", "apply-dep"),
        &three_hour_visit,
    )
    .unwrap();
    assert_eq!(applied_cents, 20000);
    assert_eq!(unbalanced_entries(db), 0);

    let ledger_after_apply = receipts::patient_ledger(db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger_after_apply.balance_cents, 160000);
    assert_eq!(ledger_after_apply.patient_due_cents, 160000);
    assert_eq!(ledger_after_apply.credit_cents, 0);

    let day_applied = day_book::day_book(db, &READER, PRAKARI_OFFICE, date("2026-11-03")).unwrap();
    let card_applied = day_applied
        .appointments
        .iter()
        .find(|card| card.appointment_id == three_hour_visit)
        .unwrap();
    assert_eq!(card_applied.deposit.as_ref().unwrap().status, "applied");
    assert!(card_applied.deposit.as_ref().unwrap().applied_at.is_some());
}

#[test]
fn every_waitlist_entry_state_and_event_follows_the_transition_table() {
    use WaitlistEntryEvent::*;
    use WaitlistEntryState::*;
    let table = [
        (Waiting, Book, Some(Booked)),
        (Waiting, Remove, Some(Removed)),
        (Booked, Book, None),
        (Booked, Remove, None),
        (Removed, Book, None),
        (Removed, Remove, None),
    ];
    for (state, event, expected) in table {
        let actual = waitlist_entry_transition(state, event).ok();
        assert_eq!(actual, expected, "{state:?} + {event:?}");
    }
    assert_eq!(waitlist_entry_allowed_actions(Waiting), &["remove"]);
    assert!(waitlist_entry_allowed_actions(Booked).is_empty());
    assert!(waitlist_entry_allowed_actions(Removed).is_empty());
}

#[test]
fn every_waitlist_offer_state_and_event_follows_the_transition_table() {
    use WaitlistOfferEvent::*;
    use WaitlistOfferState::*;
    let table = [
        (Queued, Promote, Some(Offered)),
        (Queued, Accept, None),
        (Queued, Decline, None),
        (Queued, Supersede, Some(Superseded)),
        (Offered, Promote, None),
        (Offered, Accept, Some(Accepted)),
        (Offered, Decline, Some(Declined)),
        (Offered, Supersede, Some(Superseded)),
        (Accepted, Promote, None),
        (Accepted, Accept, None),
        (Accepted, Decline, None),
        (Accepted, Supersede, None),
        (Declined, Promote, None),
        (Declined, Accept, None),
        (Declined, Decline, None),
        (Declined, Supersede, None),
        (Superseded, Promote, None),
        (Superseded, Accept, None),
        (Superseded, Decline, None),
        (Superseded, Supersede, None),
    ];
    for (state, event, expected) in table {
        let actual = waitlist_offer_transition(state, event).ok();
        assert_eq!(actual, expected, "{state:?} + {event:?}");
    }
    assert_eq!(
        waitlist_offer_allowed_actions(Offered),
        &["accept", "decline"]
    );
    assert!(waitlist_offer_allowed_actions(Queued).is_empty());
    assert!(waitlist_offer_allowed_actions(Accepted).is_empty());
    assert!(waitlist_offer_allowed_actions(Declined).is_empty());
    assert!(waitlist_offer_allowed_actions(Superseded).is_empty());
}

#[test]
fn every_appointment_deposit_state_and_event_follows_the_transition_table() {
    use AppointmentDepositEvent::*;
    use AppointmentDepositState::*;
    let table = [
        (PendingDeposit, Collect, Some(Held)),
        (PendingDeposit, Apply, None),
        (PendingDeposit, Refund, None),
        (Held, Collect, None),
        (Held, Apply, Some(Applied)),
        (Held, Refund, Some(Refunded)),
        (Applied, Collect, None),
        (Applied, Apply, None),
        (Applied, Refund, Some(Refunded)),
        (Refunded, Collect, None),
        (Refunded, Apply, None),
        (Refunded, Refund, None),
    ];
    for (state, event, expected) in table {
        let actual = deposit_transition(state, event).ok();
        assert_eq!(actual, expected, "{state:?} + {event:?}");
    }
    assert_eq!(deposit_allowed_actions(PendingDeposit), &["collect"]);
    assert_eq!(deposit_allowed_actions(Held), &["apply"]);
    assert!(deposit_allowed_actions(Applied).is_empty());
    assert!(deposit_allowed_actions(Refunded).is_empty());
}

#[test]
fn declining_all_waitlist_offers_leaves_cancelled_slot_unbooked_and_no_next_offer() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 2, 9, 0, 0)
            .unwrap(),
    ));
    let db = &books.db;
    insert_prakari_operatory(db, "op-dec", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-dec", "dr-dec");

    let (pat_a, _) = new_patient(db, "pat-dec-a", "Avery", "Decline");
    let (pat_b, _) = new_patient(db, "pat-dec-b", "Blake", "Decline");

    let cancelled_id = book_slot(
        db,
        "dec-src",
        &books.patient_id,
        "op-dec",
        "dr-dec",
        "2026-11-04T10:00:00",
        "2026-11-04T11:00:00",
    );

    waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-dec-a", "wl-dec-a"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_a,
            provider_id: Some("dr-dec"),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Normal,
            notes: None,
        },
    )
    .unwrap();
    waitlist_policy::add_waitlist_entry(
        db,
        &request("wl-dec-b", "wl-dec-b"),
        &NewWaitlistEntry {
            office_id: PRAKARI_OFFICE,
            patient_id: &pat_b,
            provider_id: Some("dr-dec"),
            appointment_type_id: None,
            needed_minutes: 60,
            priority: WaitlistPriority::Normal,
            notes: None,
        },
    )
    .unwrap();

    let cancelled = schedule::cancel_appointment_detail(
        db,
        &request("dec-cancel", "dec-cancel"),
        &cancelled_id,
        None,
    )
    .unwrap();
    assert_eq!(cancelled.waitlist_offers_created, 2);

    let board = waitlist_policy::list_waitlist(db, &READER, PRAKARI_OFFICE).unwrap();
    assert_eq!(board.offers.len(), 2);
    let offer1_id = board.offers[0].id.clone();
    let offer2_id = board.offers[1].id.clone();

    let first = waitlist_policy::decline_waitlist_offer(db, &request("dec-1", "dec-1"), &offer1_id)
        .unwrap();
    assert_eq!(first.next_offer_id.as_deref(), Some(offer2_id.as_str()));

    let second =
        waitlist_policy::decline_waitlist_offer(db, &request("dec-2", "dec-2"), &offer2_id)
            .unwrap();
    assert_eq!(second.next_offer_id, None);

    let accepted_count = count(
        db,
        "SELECT COUNT(*) FROM waitlist_offer WHERE status = 'accepted'",
    );
    assert_eq!(accepted_count, 0);
    let board_after = waitlist_policy::list_waitlist(db, &READER, PRAKARI_OFFICE).unwrap();
    assert_eq!(board_after.offers.len(), 2);
    assert!(
        board_after
            .offers
            .iter()
            .all(|offer| offer.status == "declined" && offer.allowed_actions.is_empty())
    );
    assert_eq!(board_after.entries.len(), 2);

    let day = day_book::day_book(db, &READER, PRAKARI_OFFICE, date("2026-11-04")).unwrap();
    assert!(day.appointments.is_empty());
}

#[test]
fn unknown_appointment_deposit_refuses_with_unknown_appointment_and_practice_policies_audits_denials()
 {
    let books = books();
    let db = &books.db;
    insert_prakari_operatory(db, "op-unk", PRAKARI_OFFICE);
    open_provider_and_chair(db, PRAKARI_OFFICE, "op-unk", "dr-unk");

    let missing_collect = waitlist_policy::collect_appointment_deposit(
        db,
        &request("unk-col", "unk-col"),
        "01JD00000000000000000099ZZ",
        20000,
        Tender::Card,
        None,
    );
    assert!(matches!(
        missing_collect,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::UnknownAppointment
        ))
    ));

    let missing_apply = waitlist_policy::apply_appointment_deposit(
        db,
        &request("unk-app", "unk-app"),
        "01JD00000000000000000099ZZ",
    );
    assert!(matches!(
        missing_apply,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::UnknownAppointment
        ))
    ));

    let short_visit = book_slot(
        db,
        "short-no-dep",
        &books.patient_id,
        "op-unk",
        "dr-unk",
        "2026-11-04T09:00:00",
        "2026-11-04T10:00:00",
    );
    let no_dep_collect = waitlist_policy::collect_appointment_deposit(
        db,
        &request("short-col", "short-col"),
        &short_visit,
        20000,
        Tender::Card,
        None,
    );
    assert!(matches!(
        no_dep_collect,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::NoDepositRequired
        ))
    ));
    let no_dep_apply = waitlist_policy::apply_appointment_deposit(
        db,
        &request("short-app", "short-app"),
        &short_visit,
    );
    assert!(matches!(
        no_dep_apply,
        Err(CommandError::WaitlistPolicy(
            WaitlistPolicyError::NoDepositRequired
        ))
    ));

    insert_user_with_template(db, "fd-pol-denied", "Front Desk Policy", "fd");
    let denied = waitlist_policy::practice_policies(
        db,
        &Reader {
            user_id: "fd-pol-denied",
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    let denied_audit: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = 'fd-pol-denied' AND action = 'practice_policies' \
               AND outcome = 'denied' AND permission = 'setup.catalog'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_audit, 1);

    let policies = waitlist_policy::practice_policies(db, &READER).unwrap();
    assert_eq!(policies.late_cancel_hours, 24);
    assert_eq!(policies.late_cancel_fee_cents, 0);
    assert_eq!(policies.long_visit_threshold_minutes, 120);
    assert_eq!(policies.long_visit_deposit_cents, 0);
}

#[test]
fn late_cancel_fee_posts_and_waives_on_fee_income_leaving_production_zero_while_ar_and_access_review_stay_exact()
 {
    let mut books = books();
    let denver_now = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 9, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(denver_now));
    let db = &books.db;

    insert_prakari_operatory(db, "op-fi", PRAKARI_OFFICE);
    insert_prakari_provider(db, "dr-fi");
    make_dentist(db, "dr-fi");
    insert_prakari_provider_office(db, "dr-fi", PRAKARI_OFFICE, "2026-01-01", None);
    for weekday in 0..=6 {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: Some("op-fi"),
                provider_id: None,
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: None,
                provider_id: Some("dr-fi"),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    waitlist_policy::set_practice_policies(
        db,
        &request("pol-fi", "pol-fi"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 7_500,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 0,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();

    let appt_id = book_slot(
        db,
        "fi-visit",
        &books.patient_id,
        "op-fi",
        "dr-fi",
        "2026-11-03T13:00:00",
        "2026-11-03T14:00:00",
    );
    let cancelled = schedule::cancel_appointment_detail(
        db,
        &request("fi-cancel", "fi-cancel"),
        &appt_id,
        Some(CancelReason::ScheduleConflict),
    )
    .unwrap();
    let fee_id = cancelled.late_cancel_fee_id.unwrap();

    // Production report must remain 0 gross, 0 adjustments, 0 net.
    let nov = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        ..ReportRequest::default()
    };
    let prod = catalog::run_report(db, &READER, "production", &nov).unwrap();
    assert!(prod.rows.is_empty());
    assert_eq!(
        prod.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0)
        ])
    );

    // Patient balance and AR aging still reflect the $75.00 fee receivable.
    let ledger = receipts::patient_ledger(db, &READER, &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 7_500);
    let aging = catalog::run_report(db, &READER, "ar_aging", &ReportRequest::default()).unwrap();
    assert_eq!(aging.rows[0].cells[1], Cell::Number(7_500));
    assert_eq!(aging.rows[0].cells[4], Cell::Number(7_500));

    // Waive the fee and verify production stays zero, AR clears, and access_review lists the waiver.
    common::insert_user(db, "mgr-fi", "Manager");
    assign_template(db, "mgr-fi", "om", None);
    let waived = waitlist_policy::waive_late_cancel_fee(
        db,
        &request_by("mgr-fi", "fi-waive", "fi-waive"),
        &fee_id,
        "One-time courtesy",
    )
    .unwrap();

    let prod_after = catalog::run_report(db, &READER, "production", &nov).unwrap();
    assert!(prod_after.rows.is_empty());
    assert_eq!(
        prod_after.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0)
        ])
    );
    let aging_after =
        catalog::run_report(db, &READER, "ar_aging", &ReportRequest::default()).unwrap();
    assert_eq!(aging_after.rows[0].cells[4], Cell::Number(0));

    common::insert_user(db, "own-fi", "Owner");
    assign_template(db, "own-fi", "own", None);
    let review = access_review::monthly_write_off_review(
        db,
        &Reader { user_id: "own-fi" },
        ReviewMonth::new(2026, 11).unwrap(),
    )
    .unwrap();
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].entry_id, waived.waive_journal_entry_id.unwrap());
    assert_eq!(review[0].kind, AdjustmentKind::PatientAdjustment);
    assert_eq!(review[0].amount_cents, 7_500);
}

#[test]
fn office_cancelled_suppresses_late_cancel_fee_and_dst_uses_utc_elapsed_hours() {
    let mut books = books();
    let march_before_dst = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 3, 7, 8, 30, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(march_before_dst));

    insert_prakari_operatory(&books.db, "op-oc", PRAKARI_OFFICE);
    insert_prakari_provider(&books.db, "dr-oc");
    make_dentist(&books.db, "dr-oc");
    insert_prakari_provider_office(&books.db, "dr-oc", PRAKARI_OFFICE, "2026-01-01", None);
    for weekday in 0..=6 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: Some("op-oc"),
                provider_id: None,
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: None,
                provider_id: Some("dr-oc"),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    waitlist_policy::set_practice_policies(
        &books.db,
        &request("pol-oc", "pol-oc"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 7_500,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 0,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();

    // 1. Office-initiated cancel inside 24h posts zero fee and zero journal entries.
    let office_visit = book_slot(
        &books.db,
        "oc-visit-1",
        &books.patient_id,
        "op-oc",
        "dr-oc",
        "2026-03-07T14:00:00",
        "2026-03-07T15:00:00",
    );
    let office_cancel = schedule::cancel_appointment_detail(
        &books.db,
        &request("oc-cancel-1", "oc-cancel-1"),
        &office_visit,
        Some(CancelReason::OfficeCancelled),
    )
    .unwrap();
    assert_eq!(office_cancel.late_cancel_fee_id, None);
    assert_eq!(office_cancel.late_cancel_fee_cents, None);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM late_cancel_fee"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);

    // 2. Spring-forward DST edge: 2026-03-07 08:30 MST -> 2026-03-08 09:00 MDT is 24.5h local,
    //    but only 23.5h UTC elapsed -> posts late cancel fee on ScheduleConflict.
    let spring_visit = book_slot(
        &books.db,
        "oc-visit-spring",
        &books.patient_id,
        "op-oc",
        "dr-oc",
        "2026-03-08T09:00:00",
        "2026-03-08T10:00:00",
    );
    let spring_cancel = schedule::cancel_appointment_detail(
        &books.db,
        &request("oc-cancel-spring", "oc-cancel-spring"),
        &spring_visit,
        Some(CancelReason::ScheduleConflict),
    )
    .unwrap();
    assert!(spring_cancel.late_cancel_fee_id.is_some());
    assert_eq!(spring_cancel.late_cancel_fee_cents, Some(7_500));

    // 3. Fall-back DST edge: 2026-11-01 09:30 MDT -> 2026-11-02 09:00 MST is 23.5h local,
    //    but 24.5h UTC elapsed -> must NOT post late cancel fee.
    let nov_before_fallback = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 1, 9, 30, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(nov_before_fallback));
    let fall_visit = book_slot(
        &books.db,
        "oc-visit-fall",
        &books.patient_id,
        "op-oc",
        "dr-oc",
        "2026-11-02T09:00:00",
        "2026-11-02T10:00:00",
    );
    let fall_cancel = schedule::cancel_appointment_detail(
        &books.db,
        &request("oc-cancel-fall", "oc-cancel-fall"),
        &fall_visit,
        Some(CancelReason::ScheduleConflict),
    )
    .unwrap();
    assert_eq!(fall_cancel.late_cancel_fee_id, None);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM late_cancel_fee"), 1);
}
