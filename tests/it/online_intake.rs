use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::NaiveDate;
use rusqlite::params;

use crate::common::*;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book;
use prakari::documents::{self, DocumentKind};
use prakari::fee_catalog;
use prakari::forms::{self, FormStatus, FormType};
use prakari::online_intake::{
    self, AcceptWebIntakeRequest, OnlineBookingInput, OnlineBookingOpeningsQuery,
    OnlineBookingRuleInput, OnlineFormAttestation, OnlineIntakeError, WebIntakeRequestEvent,
    WebIntakeRequestState, WebIntakeSubmission, web_intake_allowed_actions, web_intake_transition,
};
use prakari::organization::{self, ProviderRole};
use prakari::permissions::Permission;
use prakari::registration;
use prakari::schedule::BookingError;

const TINY_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const TINY_JPEG_BASE64: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
const HTML_BASE64: &str = "PGh0bWw+PGJvZHk+bm90LWEtY2FyZDwvYm9keT48L2h0bWw+";
const SECOND_PROVIDER: &str = "01JA0000000000000000000091";
const SECOND_CHAIR: &str = "01JA0000000000000000000092";
const NEW_PATIENT_TYPE: &str = "01JA0000000000000000000093";
const CROWN_PREP_TYPE: &str = "01JA0000000000000000000094";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000095";
const DELTA_CARRIER: &str = "01JA0000000000000000000096";
const DELTA_PLAN: &str = "01JA0000000000000000000097";
const FRONT_DESK_USER: &str = "01JA0000000000000000000098";
const MANAGER_USER: &str = "01JA0000000000000000000099";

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

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Self {
        let seq = NEXT_SHARE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "prakari-online-intake-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Share { root }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn setup_intake_fixture() -> (prakari::db::Db, Share) {
    let share = Share::new();
    let mut db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    db.set_share_root(share.root.clone());
    insert_user_with_template(&db, FRONT_DESK_USER, "Front Desk", "fd");
    insert_user_with_template(&db, MANAGER_USER, "Office Manager", "om");
    execute(
        &db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        params![PRAKARI_PROVIDER],
    );
    execute(
        &db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2020-01-01')",
        params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Chair 1', 'chair')",
        params![PRAKARI_OPERATORY, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, 'Dr. Oon', 'dentist')",
        params![SECOND_PROVIDER, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2020-01-01')",
        params![SECOND_PROVIDER, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'Chair 2', 'chair')",
        params![SECOND_CHAIR, PRAKARI_OFFICE],
    );
    for weekday in 0..=6 {
        execute(
            &db,
            "INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, '08:00', '17:00', '2020-01-01')",
            params![PRAKARI_OFFICE, weekday],
        );
    }
    execute(
        &db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'New patient / exam', '#2563eb', 'dentist', 60)",
        params![NEW_PATIENT_TYPE, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) \
         VALUES (?1, ?2, 'Crown prep', '#7c3aed', 'dentist', 90)",
        params![CROWN_PREP_TYPE, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Delta Allowed')",
        params![ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental')",
        params![DELTA_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, 'PPO', ?4)",
        params![
            DELTA_PLAN,
            PRAKARI_PRACTICE,
            DELTA_CARRIER,
            ALLOWED_SCHEDULE
        ],
    );
    (db, share)
}

#[test]
fn online_intake_schema_enforces_checks_and_indexes_all_foreign_keys() {
    let (db, _share) = setup_intake_fixture();

    let rule_indexes = indexed_columns(&db, "online_booking_rule");
    assert!(rule_indexes.contains(&vec!["office_id".to_string()]));
    assert!(rule_indexes.contains(&vec!["appointment_type_id".to_string()]));

    let request_indexes = indexed_columns(&db, "web_intake_request");
    for expected in [
        "office_id",
        "requested_appointment_type_id",
        "requested_provider_id",
        "insurance_plan_id",
        "patient_id",
        "appointment_id",
        "decided_by",
        "command_id",
    ] {
        assert!(
            request_indexes.contains(&vec![expected.to_string()]),
            "missing index on web_intake_request.{expected}"
        );
    }

    assert!(
        db.conn()
            .execute(
                "INSERT INTO online_booking_rule (id, office_id, appointment_type_id, earliest_time, latest_time) \
                 VALUES ('r1', ?1, ?2, '16:00', '08:00')",
                params![PRAKARI_OFFICE, NEW_PATIENT_TYPE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO online_booking_rule (id, office_id, appointment_type_id, enabled) \
                 VALUES ('r2', ?1, ?2, 2)",
                params![PRAKARI_OFFICE, NEW_PATIENT_TYPE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO web_intake_request \
                 (id, office_id, first_name, last_name, birth_date, requested_appointment_type_id, status, submitted_at) \
                 VALUES ('w1', ?1, '   ', 'Doe', '1990-01-01', ?2, 'pending', '2026-11-04T15:00:00Z')",
                params![PRAKARI_OFFICE, NEW_PATIENT_TYPE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO web_intake_request \
                 (id, office_id, first_name, last_name, birth_date, requested_appointment_type_id, status, submitted_at) \
                 VALUES ('w2', ?1, 'Jane', 'Doe', '1990-01-01', ?2, 'bogus', '2026-11-04T15:00:00Z')",
                params![PRAKARI_OFFICE, NEW_PATIENT_TYPE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO web_intake_request \
                 (id, office_id, first_name, last_name, birth_date, requested_appointment_type_id, status, submitted_at, decided_at, decided_by) \
                 VALUES ('w3', ?1, 'Jane', 'Doe', '1990-01-01', ?2, 'accepted', '2026-11-04T15:00:00Z', '2026-11-04T16:00:00Z', ?3)",
                params![PRAKARI_OFFICE, NEW_PATIENT_TYPE, FRONT_DESK_USER],
            )
            .is_err()
    );
}

#[test]
fn every_web_intake_request_state_and_event_follows_the_transition_table() {
    let cases = [
        (
            WebIntakeRequestState::Pending,
            WebIntakeRequestEvent::Accept,
            Ok(WebIntakeRequestState::Accepted),
        ),
        (
            WebIntakeRequestState::Pending,
            WebIntakeRequestEvent::Decline,
            Ok(WebIntakeRequestState::Declined),
        ),
        (
            WebIntakeRequestState::Accepted,
            WebIntakeRequestEvent::Accept,
            Err(()),
        ),
        (
            WebIntakeRequestState::Accepted,
            WebIntakeRequestEvent::Decline,
            Err(()),
        ),
        (
            WebIntakeRequestState::Declined,
            WebIntakeRequestEvent::Accept,
            Err(()),
        ),
        (
            WebIntakeRequestState::Declined,
            WebIntakeRequestEvent::Decline,
            Err(()),
        ),
    ];
    for (state, event, expected) in cases {
        let actual = web_intake_transition(state, event);
        match expected {
            Ok(target) => assert_eq!(actual.unwrap(), target),
            Err(()) => assert!(matches!(
                actual,
                Err(OnlineIntakeError::RequestAlreadyDecided)
            )),
        }
    }
    assert_eq!(
        web_intake_allowed_actions(WebIntakeRequestState::Pending),
        &["accept", "decline"]
    );
    assert_eq!(
        web_intake_allowed_actions(WebIntakeRequestState::Accepted),
        &[] as &[&str]
    );
    assert_eq!(
        web_intake_allowed_actions(WebIntakeRequestState::Declined),
        &[] as &[&str]
    );
}

#[test]
fn accepting_a_web_intake_request_creates_patient_attaches_card_images_and_books_new_patient_exam_without_retyping()
 {
    let (db, _share) = setup_intake_fixture();

    let bad_mime = online_intake::submit_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "bad-mime"),
        &WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: "Elena",
            last_name: "Morales",
            birth_date: date("1989-07-14"),
            mobile_phone: Some("(312) 555-0194"),
            email: Some("elena.morales@example.test"),
            chief_concern: Some("Sensitivity on upper left molar"),
            requested_appointment_type_id: NEW_PATIENT_TYPE,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: Some("2026-11-05T10:00:00"),
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: Some("DL-883920"),
            group_number: Some("GRP-410"),
            card_front_base64: Some(HTML_BASE64),
            card_back_base64: None,
            pre_arrival_forms_completed: false,
        },
    );
    assert!(matches!(
        bad_mime,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::UnsupportedCardMediaType
        ))
    ));

    let submitted = online_intake::submit_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "submit-w1-01"),
        &WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: "Elena",
            last_name: "Morales",
            birth_date: date("1989-07-14"),
            mobile_phone: Some("(312) 555-0194"),
            email: Some("elena.morales@example.test"),
            chief_concern: Some("Sensitivity on upper left molar"),
            requested_appointment_type_id: NEW_PATIENT_TYPE,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: Some("2026-11-05T10:00:00"),
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: Some("DL-883920"),
            group_number: Some("GRP-410"),
            card_front_base64: Some(TINY_PNG_BASE64),
            card_back_base64: Some(TINY_JPEG_BASE64),
            pre_arrival_forms_completed: false,
        },
    )
    .unwrap();
    assert_eq!(submitted.status, WebIntakeRequestState::Pending);
    assert!(submitted.has_card_front);
    assert!(submitted.has_card_back);
    assert_eq!(
        submitted.chief_concern.as_deref(),
        Some("Sensitivity on upper left molar")
    );

    let pending =
        online_intake::list_web_intake_requests(&db, &reader(FRONT_DESK_USER), PRAKARI_OFFICE)
            .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, submitted.id);

    let openings = online_intake::web_intake_request_openings(
        &db,
        &reader(FRONT_DESK_USER),
        &submitted.id,
        date("2026-11-05"),
        date("2026-11-06"),
        None,
    )
    .unwrap();
    assert!(!openings.is_empty());
    assert!(
        openings
            .iter()
            .all(|slot| slot.provider_id == PRAKARI_PROVIDER)
    );
    let picked = &openings[0];

    let accepted = online_intake::accept_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "accept-w1-01"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: &picked.starts_local,
            minutes: picked.minutes,
            operatory_id: &picked.operatory_id,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    )
    .unwrap();
    assert_eq!(accepted.card_document_ids.len(), 2);
    assert!(accepted.coverage_id.is_some());

    let reg = registration::registration_view(&db, &reader(FRONT_DESK_USER), &accepted.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(reg.display_name, "Elena Morales");
    assert_eq!(reg.birth_date, Some(date("1989-07-14")));
    assert_eq!(reg.mobile_phone.as_deref(), Some("3125550194"));
    assert_eq!(reg.email.as_deref(), Some("elena.morales@example.test"));
    assert_eq!(reg.coverage.len(), 1);
    assert_eq!(reg.coverage[0].insurance_plan_id, DELTA_PLAN);
    assert_eq!(reg.coverage[0].member_id.as_deref(), Some("DL-883920"));
    assert_eq!(reg.coverage[0].group_number.as_deref(), Some("GRP-410"));
    assert_eq!(reg.coverage[0].card_documents.len(), 2);

    let front_file = registration::coverage_card_file(
        &db,
        &reader(FRONT_DESK_USER),
        &accepted.patient_id,
        &reg.coverage[0].coverage_id,
        &reg.coverage[0].card_documents[0].document_id,
    )
    .unwrap();
    assert_eq!(front_file.media_type, "image/png");
    let back_file = registration::coverage_card_file(
        &db,
        &reader(FRONT_DESK_USER),
        &accepted.patient_id,
        &reg.coverage[0].coverage_id,
        &reg.coverage[0].card_documents[1].document_id,
    )
    .unwrap();
    assert_eq!(back_file.media_type, "image/jpeg");

    let book_date = NaiveDate::parse_from_str(&picked.starts_local[..10], "%Y-%m-%d").unwrap();
    let book =
        day_book::day_book(&db, &reader(FRONT_DESK_USER), PRAKARI_OFFICE, book_date).unwrap();
    let visit = book
        .appointments
        .iter()
        .find(|row| row.appointment_id == accepted.appointment_id)
        .expect("booked appointment must appear on day book");
    assert_eq!(visit.patient_id, accepted.patient_id);
    assert_eq!(
        visit.appointment_type.as_ref().map(|kind| kind.id.as_str()),
        Some(NEW_PATIENT_TYPE)
    );
    assert!(
        visit
            .provider_segments
            .iter()
            .any(|segment| segment.provider_id == PRAKARI_PROVIDER)
    );

    let second_accept = online_intake::accept_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "accept-w1-01-again"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: &picked.starts_local,
            minutes: picked.minutes,
            operatory_id: &picked.operatory_id,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    );
    assert!(matches!(
        second_accept,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::RequestAlreadyDecided
        ))
    ));
}

#[test]
fn accepting_a_web_intake_request_without_plan_still_attaches_card_images_to_chart_documents() {
    let (db, _share) = setup_intake_fixture();
    let submitted = online_intake::submit_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "submit-no-plan"),
        &WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: "Noah",
            last_name: "Kim",
            birth_date: date("1994-03-22"),
            mobile_phone: Some("3125550188"),
            email: Some("noah.kim@example.test"),
            chief_concern: Some("New patient checkup"),
            requested_appointment_type_id: NEW_PATIENT_TYPE,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: None,
            insurance_plan_id: None,
            member_id: None,
            group_number: None,
            card_front_base64: Some(TINY_PNG_BASE64),
            card_back_base64: None,
            pre_arrival_forms_completed: false,
        },
    )
    .unwrap();
    let accepted = online_intake::accept_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "accept-no-plan"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: "2026-11-05T09:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    )
    .unwrap();
    assert!(accepted.coverage_id.is_none());
    assert_eq!(accepted.card_document_ids.len(), 1);
    let docs = documents::chart_documents(&db, &reader(PRAKARI_ACTOR), &accepted.chart_id).unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].kind, DocumentKind::InsuranceCard.as_str());
    assert_eq!(docs[0].media_type, "image/png");
}

#[test]
fn declining_a_web_intake_request_transitions_to_declined_and_blocks_reaccepting() {
    let (db, _share) = setup_intake_fixture();
    let submitted = online_intake::submit_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "submit-decline"),
        &WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: "Owen",
            last_name: "Park",
            birth_date: date("1985-05-10"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            requested_appointment_type_id: NEW_PATIENT_TYPE,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: None,
            insurance_plan_id: None,
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            pre_arrival_forms_completed: false,
        },
    )
    .unwrap();
    let declined = online_intake::decline_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "decline-req"),
        &submitted.id,
    )
    .unwrap();
    assert_eq!(declined.status, WebIntakeRequestState::Declined);
    assert!(declined.allowed_actions.is_empty());
    let pending =
        online_intake::list_web_intake_requests(&db, &reader(FRONT_DESK_USER), PRAKARI_OFFICE)
            .unwrap();
    assert!(pending.is_empty());
}

#[test]
fn online_booking_openings_offers_only_released_types_times_capable_chairs_available_providers_and_in_network_status()
 {
    let (db, _share) = setup_intake_fixture();
    organization::set_appointment_type_operatory(
        &db,
        &cmd(MANAGER_USER, "cap-chair1"),
        NEW_PATIENT_TYPE,
        PRAKARI_OPERATORY,
        true,
    )
    .unwrap();
    fee_catalog::set_provider_plan_network(
        &db,
        &cmd(MANAGER_USER, "oon-provider"),
        SECOND_PROVIDER,
        DELTA_PLAN,
        false,
    )
    .unwrap();
    execute(
        &db,
        "INSERT INTO availability_rule (office_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, 4, '11:00', '15:00', '2020-01-01')",
        params![PRAKARI_OFFICE, PRAKARI_PROVIDER],
    );
    online_intake::set_online_booking_rule(
        &db,
        &cmd(MANAGER_USER, "rule-np"),
        &OnlineBookingRuleInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            enabled: true,
            earliest_time: "09:00",
            latest_time: "15:00",
            require_in_network: true,
            require_pre_arrival_forms: true,
        },
    )
    .unwrap();

    let openings = online_intake::online_booking_openings(
        &db,
        &reader(FRONT_DESK_USER),
        &OnlineBookingOpeningsQuery {
            office_id: PRAKARI_OFFICE,
            from: date("2026-11-05"),
            through: date("2026-11-05"),
            appointment_type_id: None,
            provider_id: None,
            insurance_plan_id: Some(DELTA_PLAN),
            minutes: None,
        },
    )
    .unwrap();

    assert_eq!(openings.released_types.len(), 1);
    assert_eq!(
        openings.released_types[0].appointment_type_id,
        NEW_PATIENT_TYPE
    );
    assert!(!openings.slots.is_empty());
    for slot in &openings.slots {
        assert_eq!(slot.appointment_type_id, NEW_PATIENT_TYPE);
        assert_eq!(slot.operatory_id, PRAKARI_OPERATORY);
        assert_eq!(slot.provider_id, PRAKARI_PROVIDER);
        assert_eq!(slot.in_network, Some(true));
        let hhmm = &slot.starts_local[11..16];
        assert!(
            hhmm >= "11:00",
            "slot {hhmm} started before provider availability 11:00"
        );
        assert!(hhmm <= "14:00", "60-min slot {hhmm} ended after 15:00");
    }
    assert!(
        openings
            .slots
            .iter()
            .any(|slot| &slot.starts_local[11..16] == "11:00")
    );

    let unreleased_query = online_intake::online_booking_openings(
        &db,
        &reader(FRONT_DESK_USER),
        &OnlineBookingOpeningsQuery {
            office_id: PRAKARI_OFFICE,
            from: date("2026-11-05"),
            through: date("2026-11-05"),
            appointment_type_id: Some(CROWN_PREP_TYPE),
            provider_id: None,
            insurance_plan_id: None,
            minutes: None,
        },
    )
    .unwrap();
    assert!(unreleased_query.slots.is_empty());
}

#[test]
fn create_online_booking_enforces_rules_files_required_forms_and_appears_on_day_book_immediately() {
    let (db, _share) = setup_intake_fixture();
    organization::set_appointment_type_operatory(
        &db,
        &cmd(MANAGER_USER, "cap-chair1"),
        NEW_PATIENT_TYPE,
        PRAKARI_OPERATORY,
        true,
    )
    .unwrap();
    fee_catalog::set_provider_plan_network(
        &db,
        &cmd(MANAGER_USER, "oon-provider"),
        SECOND_PROVIDER,
        DELTA_PLAN,
        false,
    )
    .unwrap();
    execute(
        &db,
        "INSERT INTO availability_rule (office_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, 4, '11:00', '15:00', '2020-01-01')",
        params![PRAKARI_OFFICE, PRAKARI_PROVIDER],
    );
    online_intake::set_online_booking_rule(
        &db,
        &cmd(MANAGER_USER, "rule-np"),
        &OnlineBookingRuleInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            enabled: true,
            earliest_time: "09:00",
            latest_time: "15:00",
            require_in_network: true,
            require_pre_arrival_forms: true,
        },
    )
    .unwrap();

    let all_three_forms = [
        OnlineFormAttestation {
            form_type: FormType::HipaaAcknowledgment,
            signer_name: "Priya Nair",
            signed_on: None,
            filed_from: Some("web-portal-203.0.113.7"),
            document_base64: None,
        },
        OnlineFormAttestation {
            form_type: FormType::FinancialPolicy,
            signer_name: "Priya Nair",
            signed_on: None,
            filed_from: Some("web-portal-203.0.113.7"),
            document_base64: None,
        },
        OnlineFormAttestation {
            form_type: FormType::TreatmentConsent,
            signer_name: "Priya Nair",
            signed_on: None,
            filed_from: Some("web-portal-203.0.113.7"),
            document_base64: None,
        },
    ];

    let unreleased = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-unreleased"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: CROWN_PREP_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: Some("3125550155"),
            email: Some("priya.nair@example.test"),
            chief_concern: Some("New patient exam"),
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: Some("DL-9001"),
            group_number: Some("G-12"),
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        unreleased,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::AppointmentTypeNotReleased
        ))
    ));

    let too_early = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-too-early"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T08:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        too_early,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::TimeNotReleased
        ))
    ));

    let outside_provider_hours = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-provider-unavailable"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T09:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        outside_provider_hours,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::ProviderUnavailable
        ))
    ));

    let incapable_chair = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-incapable"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: SECOND_CHAIR,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        incapable_chair,
        Err(CommandError::Booking(
            BookingError::OperatoryNotCapable { .. }
        ))
    ));

    let out_of_network = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-oon"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: SECOND_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        out_of_network,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::ProviderOutOfNetwork
        ))
    ));

    let incomplete_forms = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-incomplete-forms"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms[..2],
        },
    );
    assert!(matches!(
        incomplete_forms,
        Err(CommandError::OnlineIntake(
            OnlineIntakeError::RequiredFormsIncomplete
        ))
    ));

    let created = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-valid"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Priya",
            last_name: "Nair",
            birth_date: date("1992-08-19"),
            mobile_phone: Some("3125550155"),
            email: Some("priya.nair@example.test"),
            chief_concern: Some("New patient exam"),
            insurance_plan_id: Some(DELTA_PLAN),
            member_id: Some("DL-9001"),
            group_number: Some("G-12"),
            card_front_base64: Some(TINY_PNG_BASE64),
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    )
    .unwrap();
    assert_eq!(created.form_signature_ids.len(), 3);
    assert_eq!(created.missing_forms_count, 0);
    assert_eq!(created.card_document_ids.len(), 1);

    let filed_forms =
        forms::patient_forms(&db, &reader(FRONT_DESK_USER), &created.patient_id).unwrap();
    assert_eq!(filed_forms.missing_count, 0);
    for summary in &filed_forms.forms {
        assert!(matches!(
            &summary.status,
            FormStatus::OnFile { signer_name, filed_from, .. }
                if signer_name == "Priya Nair" && filed_from == "web-portal-203.0.113.7"
        ));
    }

    let book = day_book::day_book(
        &db,
        &reader(FRONT_DESK_USER),
        PRAKARI_OFFICE,
        date("2026-11-05"),
    )
    .unwrap();
    let visit = book
        .appointments
        .iter()
        .find(|row| row.appointment_id == created.appointment_id)
        .expect("online booking must appear on practice schedule immediately");
    assert_eq!(visit.patient_name, "Priya Nair");
    assert_eq!(visit.missing_forms_count, Some(0));

    let overlap = online_intake::create_online_booking(
        &db,
        &cmd(FRONT_DESK_USER, "book-overlap"),
        &OnlineBookingInput {
            office_id: PRAKARI_OFFICE,
            appointment_type_id: NEW_PATIENT_TYPE,
            starts_local: "2026-11-05T11:00:00",
            minutes: Some(60),
            provider_id: PRAKARI_PROVIDER,
            operatory_id: PRAKARI_OPERATORY,
            exam_dentist_id: None,
            first_name: "Second",
            last_name: "Caller",
            birth_date: date("1990-02-02"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            insurance_plan_id: None,
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            completed_forms: &all_three_forms,
        },
    );
    assert!(matches!(
        overlap,
        Err(CommandError::Booking(
            BookingError::ResourceAlreadyReserved { .. }
        ))
    ));
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM person WHERE first_name = 'Second'"
        ),
        0
    );
}

#[test]
fn online_intake_permissions_and_office_scoping_are_checked_before_lookup_and_audited() {
    let (db, _share) = setup_intake_fixture();
    insert_prakari_chicago_office(&db);
    let chicago_only = "01JA00000000000000000000A1";
    insert_user(&db, chicago_only, "Chicago Desk");
    assign_template(&db, chicago_only, "fd", Some(PRAKARI_CHICAGO_OFFICE));

    let submitted = online_intake::submit_web_intake_request(
        &db,
        &cmd(FRONT_DESK_USER, "scope-submit"),
        &WebIntakeSubmission {
            office_id: PRAKARI_OFFICE,
            first_name: "Scoped",
            last_name: "Patient",
            birth_date: date("1991-06-11"),
            mobile_phone: None,
            email: None,
            chief_concern: None,
            requested_appointment_type_id: NEW_PATIENT_TYPE,
            requested_provider_id: Some(PRAKARI_PROVIDER),
            requested_starts_local: None,
            insurance_plan_id: None,
            member_id: None,
            group_number: None,
            card_front_base64: None,
            card_back_base64: None,
            pre_arrival_forms_completed: false,
        },
    )
    .unwrap();

    let denied_accept = online_intake::accept_web_intake_request(
        &db,
        &cmd(chicago_only, "accept-other-office"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: "2026-11-05T11:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    );
    assert!(matches!(
        denied_accept,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));

    let denied_unknown = online_intake::accept_web_intake_request(
        &db,
        &cmd(chicago_only, "accept-unknown"),
        &AcceptWebIntakeRequest {
            request_id: "01JA00000000000000000099ZZ",
            starts_local: "2026-11-05T11:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    );
    assert!(matches!(
        denied_unknown,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));

    let edit_only = "01JA00000000000000000000A2";
    insert_user(&db, edit_only, "Edit Only");
    create_role(
        &db,
        "role-edit-only",
        "Edit only",
        &[Permission::PatientEdit],
    );
    assign_role(&db, edit_only, "role-edit-only", None);
    let denied_no_book = online_intake::accept_web_intake_request(
        &db,
        &cmd(edit_only, "accept-no-book"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: "2026-11-05T11:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    );
    assert!(matches!(
        denied_no_book,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleBook
        })
    ));

    let book_only = "01JA00000000000000000000A3";
    insert_user(&db, book_only, "Book Only");
    create_role(
        &db,
        "role-book-only",
        "Book only",
        &[Permission::ScheduleBook],
    );
    assign_role(&db, book_only, "role-book-only", None);
    let denied_no_edit = online_intake::accept_web_intake_request(
        &db,
        &cmd(book_only, "accept-no-edit"),
        &AcceptWebIntakeRequest {
            request_id: &submitted.id,
            starts_local: "2026-11-05T11:00:00",
            minutes: 60,
            operatory_id: PRAKARI_OPERATORY,
            provider_id: None,
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    );
    assert!(matches!(
        denied_no_edit,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit
        })
    ));

    let denied_rules_read =
        online_intake::list_online_booking_rules(&db, &reader(FRONT_DESK_USER), PRAKARI_OFFICE);
    assert!(matches!(
        denied_rules_read,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    let denied_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'list_online_booking_rules' \
               AND outcome = 'denied' AND permission = 'setup.catalog'",
            [FRONT_DESK_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_count, 1);

    let _ = ProviderRole::Dentist;
}
