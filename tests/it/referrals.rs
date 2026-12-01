use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use chrono::NaiveDate;
use prakari::chart_state::{self, LayerKind};
use prakari::chart_summary;
use prakari::clinical::{AnatomicalTargetInput, ClinicalError};
use prakari::commands::{CommandError, Reader};
use prakari::db::Db;
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::local_time::LocalRange;
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::patients::NewPerson;
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::referrals::{
    self, ConsultReport, NewOutgoingReferral, OutgoingReferralStatusUpdate, ReferralAction,
    ReferralDirection, ReferralError, ReferralEvent, ReferralProviderInput, ReferralRefusal,
    ReferralState, ReferralUrgency, SpecialistReport, allowed_actions, transition,
};
use prakari::registration::{self, NewRegistration, Registrant};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const ENDO_CODE: &str = "01JA0000000000000000009100";
const CARRIER: &str = "01JA0000000000000000009101";
const PLAN: &str = "01JA0000000000000000009102";
const COVERAGE: &str = "01JA0000000000000000009103";
const OTHER_PATIENT: &str = "01JA0000000000000000009110";
const OTHER_PERSON: &str = "01JA0000000000000000009111";
const OTHER_CHART: &str = "01JA0000000000000000009112";
const CHART_ONLY_USER: &str = "01JA0000000000000000009120";
const CHART_ONLY_ROLE: &str = "01JA0000000000000000009121";
const DENVER_ONLY_USER: &str = "01JA0000000000000000009122";
const DENVER_ONLY_ROLE: &str = "01JA0000000000000000009123";
const NO_SCHEDULE_USER: &str = "01JA0000000000000000009124";
const NO_SCHEDULE_ROLE: &str = "01JA0000000000000000009125";
const CHICAGO_PERSON: &str = "01JA0000000000000000009130";
const CHICAGO_PATIENT: &str = "01JA0000000000000000009131";
const CHICAGO_CHART: &str = "01JA0000000000000000009132";

static NEXT_SHARE: AtomicUsize = AtomicUsize::new(0);

struct Share {
    root: PathBuf,
}

impl Share {
    fn new() -> Share {
        let root = std::env::temp_dir().join(format!(
            "prakari-referrals-{}-{}",
            std::process::id(),
            NEXT_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        Share { root }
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

fn insert_endo_code(db: &Db) {
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) \
         VALUES (?1, ?2, 'D3330', 'tooth', 'root_canal')",
        [ENDO_CODE, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', 'Endodontic therapy, molar tooth')",
        [ENDO_CODE],
    );
}

fn insure_chart(db: &Db, chart_id: &str, person_id: &str) {
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO Premier')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, group_number, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-1900', 'GRP-42', 'primary', '2020-01-01')",
        [COVERAGE, chart_id, PLAN, person_id],
    );
}

fn seed_other_chart(db: &Db) {
    execute(
        db,
        "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Other', 'Patient')",
        [OTHER_PERSON],
    );
    execute(
        db,
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        [
            OTHER_PATIENT,
            OTHER_PERSON,
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
        ],
    );
    execute(
        db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        [OTHER_CHART, OTHER_PATIENT],
    );
}

fn register_chart_doc(db: &Db, share: &Share, chart_id: &str, name: &str, key: &str) -> String {
    let relative = format!("{chart_id}/{name}");
    share.write(&relative, b"\x89PNG\r\n\x1a\nfake-radiograph");
    documents::register_document(
        db,
        &request(key, key),
        &NewDocument {
            chart_id,
            relative_path: &relative,
            kind: DocumentKind::Radiograph,
            teeth: &["19"],
            procedure_id: None,
            provider_id: Some(PRAKARI_PROVIDER),
            acquired_on: Some(date("2026-11-01")),
        },
    )
    .unwrap()
}

fn add_endo_provider(db: &Db) -> String {
    referrals::set_referral_provider(
        db,
        &request("endo-provider", "endo-provider"),
        &ReferralProviderInput {
            id: None,
            name: "Dr. Nadia Okafor",
            specialty: "Endodontics",
            practice_name: Some("Front Range Endodontics"),
            phone: Some("303-555-0191"),
            email: Some("referrals@frontrangeendo.example"),
            direction: ReferralDirection::Outgoing,
            retired: false,
        },
    )
    .unwrap()
    .id
}

fn add_referring_dentist(db: &Db) -> (String, String) {
    let set = referrals::set_referral_provider(
        db,
        &request("incoming-dentist", "incoming-dentist"),
        &ReferralProviderInput {
            id: None,
            name: "Dr. Samuel Reyes",
            specialty: "General Dentistry",
            practice_name: Some("LoDo Family Dental"),
            phone: Some("303-555-0192"),
            email: Some("dr.reyes@lodofamily.example"),
            direction: ReferralDirection::Incoming,
            retired: false,
        },
    )
    .unwrap();
    (set.id, set.referral_source_id.unwrap())
}

fn index_columns_for_table(db: &Db, table: &str) -> BTreeSet<Vec<String>> {
    let mut list = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list(?1)")
        .unwrap();
    let names: Vec<String> = list
        .query_map([table], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut sets = BTreeSet::new();
    for name in names {
        let mut info = db
            .conn()
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        let cols: Vec<String> = info
            .query_map([name], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        sets.insert(cols);
    }
    sets
}

fn has_index_prefix(indexes: &BTreeSet<Vec<String>>, prefix: &[&str]) -> bool {
    indexes.iter().any(|cols| {
        cols.len() >= prefix.len()
            && cols
                .iter()
                .zip(prefix.iter())
                .all(|(col, expected)| col == expected)
    })
}

#[test]
fn every_referral_state_and_event_follows_the_transition_table() {
    use ReferralAction as A;
    use ReferralEvent as E;
    use ReferralRefusal as R;
    use ReferralState as S;

    let cases: [(S, E, Result<S, R>); 12] = [
        (S::Sent, E::Schedule, Ok(S::Scheduled)),
        (S::Sent, E::Complete, Ok(S::Completed)),
        (S::Sent, E::MarkLost, Ok(S::Lost)),
        (S::Scheduled, E::Schedule, Err(R::AlreadyScheduled)),
        (S::Scheduled, E::Complete, Ok(S::Completed)),
        (S::Scheduled, E::MarkLost, Ok(S::Lost)),
        (S::Completed, E::Schedule, Err(R::AlreadyCompleted)),
        (S::Completed, E::Complete, Err(R::AlreadyCompleted)),
        (S::Completed, E::MarkLost, Err(R::AlreadyCompleted)),
        (S::Lost, E::Schedule, Err(R::AlreadyLost)),
        (S::Lost, E::Complete, Err(R::AlreadyLost)),
        (S::Lost, E::MarkLost, Err(R::AlreadyLost)),
    ];
    for (state, event, expected) in cases {
        assert_eq!(transition(state, event), expected, "{state:?} + {event:?}");
    }
    assert_eq!(
        allowed_actions(S::Sent),
        vec![A::Schedule, A::Complete, A::MarkLost]
    );
    assert_eq!(
        allowed_actions(S::Scheduled),
        vec![A::Complete, A::MarkLost]
    );
    assert_eq!(allowed_actions(S::Completed), vec![]);
    assert_eq!(allowed_actions(S::Lost), vec![]);
}

#[test]
fn referral_tables_enforce_checks_and_every_foreign_key_is_indexed() {
    let books = books();
    let db = &books.db;

    let rp_idx = index_columns_for_table(db, "referral_provider");
    assert!(has_index_prefix(&rp_idx, &["practice_id"]));
    assert!(has_index_prefix(&rp_idx, &["referral_source_id"]));

    let out_idx = index_columns_for_table(db, "outgoing_referral");
    for col in [
        "chart_id",
        "patient_id",
        "office_id",
        "recipient_provider_id",
        "referring_provider_id",
        "plan_item_id",
        "note_id",
        "report_document_id",
        "command_id",
    ] {
        assert!(has_index_prefix(&out_idx, &[col]), "missing index on {col}");
    }
    assert!(has_index_prefix(&out_idx, &["coverage_id", "chart_id"]));

    let doc_idx = index_columns_for_table(db, "outgoing_referral_document");
    assert!(has_index_prefix(&doc_idx, &["referral_id"]));
    assert!(has_index_prefix(&doc_idx, &["document_id"]));

    let in_idx = index_columns_for_table(db, "incoming_referral");
    for col in [
        "patient_id",
        "office_id",
        "referring_provider_id",
        "referral_source_id",
        "consult_report_sent_by",
        "command_id",
    ] {
        assert!(has_index_prefix(&in_idx, &[col]), "missing index on {col}");
    }

    assert!(
        db.conn()
            .execute(
                "INSERT INTO referral_provider (id, practice_id, name, specialty, direction) \
                 VALUES ('rp-bad-dir', ?1, 'Dr. X', 'Endo', 'sideways')",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO referral_provider (id, practice_id, name, specialty, direction) \
                 VALUES ('rp-blank', ?1, '   ', 'Endo', 'outgoing')",
                [PRAKARI_PRACTICE],
            )
            .is_err()
    );

    let endo_id = add_endo_provider(db);
    let (inc_provider_id, inc_source_id) = add_referring_dentist(db);
    let cmd_id: String = db
        .conn()
        .query_row("SELECT id FROM command ORDER BY id LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();

    assert!(
        db.conn()
            .execute(
                "INSERT INTO outgoing_referral \
                 (id, chart_id, patient_id, office_id, recipient_provider_id, referring_provider_id, \
                  reason, urgency, status, sent_on, command_id) \
                 VALUES ('or-completed-no-date', ?1, ?2, ?3, ?4, ?5, 'RCT', 'urgent', 'completed', '2026-11-01', ?6)",
                [
                    &books.chart_id,
                    &books.patient_id,
                    PRAKARI_OFFICE,
                    &endo_id,
                    PRAKARI_PROVIDER,
                    &cmd_id,
                ],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO outgoing_referral \
                 (id, chart_id, patient_id, office_id, recipient_provider_id, referring_provider_id, \
                  reason, urgency, status, sent_on, scheduled_on, command_id) \
                 VALUES ('or-sched-before-sent', ?1, ?2, ?3, ?4, ?5, 'RCT', 'urgent', 'scheduled', '2026-11-05', '2026-11-04', ?6)",
                [
                    &books.chart_id,
                    &books.patient_id,
                    PRAKARI_OFFICE,
                    &endo_id,
                    PRAKARI_PROVIDER,
                    &cmd_id,
                ],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO outgoing_referral \
                 (id, chart_id, patient_id, office_id, recipient_provider_id, referring_provider_id, \
                  reason, urgency, status, sent_on, report_summary, command_id) \
                 VALUES ('or-report-when-sent', ?1, ?2, ?3, ?4, ?5, 'RCT', 'routine', 'sent', '2026-11-05', 'Done', ?6)",
                [
                    &books.chart_id,
                    &books.patient_id,
                    PRAKARI_OFFICE,
                    &endo_id,
                    PRAKARI_PROVIDER,
                    &cmd_id,
                ],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO incoming_referral \
                 (id, patient_id, office_id, referring_provider_id, referral_source_id, \
                  received_on, consult_report_sent_on, consult_report_summary, consult_report_sent_by, command_id) \
                 VALUES ('ir-before-rec', ?1, ?2, ?3, ?4, '2026-11-05', '2026-11-04', 'Summary', ?5, ?6)",
                [
                    &books.patient_id,
                    PRAKARI_OFFICE,
                    &inc_provider_id,
                    &inc_source_id,
                    PRAKARI_ACTOR,
                    &cmd_id,
                ],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO incoming_referral \
                 (id, patient_id, office_id, referring_provider_id, referral_source_id, \
                  received_on, consult_report_sent_on, command_id) \
                 VALUES ('ir-half-consult', ?1, ?2, ?3, ?4, '2026-11-05', '2026-11-06', ?5)",
                [
                    &books.patient_id,
                    PRAKARI_OFFICE,
                    &inc_provider_id,
                    &inc_source_id,
                    &cmd_id,
                ],
            )
            .is_err()
    );
}

#[test]
fn outgoing_referral_records_recipient_tooth_reason_urgency_with_radiograph_note_and_insurance_and_tracks_statuses()
 {
    let mut books = books();
    let share = Share::new();
    books.db.set_share_root(share.root.clone());
    let db = &books.db;
    insert_endo_code(db);
    insure_chart(db, &books.chart_id, &books.person_id);
    seed_other_chart(db);

    let endo_id = add_endo_provider(db);
    let doc_id = register_chart_doc(db, &share, &books.chart_id, "tooth19-pa.png", "reg-pa-19");
    let other_doc_id = register_chart_doc(db, &share, OTHER_CHART, "other-pa.png", "reg-other-pa");

    let note_id = notes::add_note_revision(
        db,
        &request("endo-note", "endo-note"),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body: "S: Lingering thermal pain lower left. O: #19 percussion positive. A: Irreversible pulpitis #19. P: Refer to endodontist.",
        },
        &RevisionDetails {
            appointment_id: None,
            teeth: &["19"],
            reason: None,
        },
    )
    .unwrap();

    let saved = plans::save_plan_version(
        db,
        &request("plan-endo-19", "plan-endo-19"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Initial plan",
            items: &[PlannedItem {
                procedure_code_id: ENDO_CODE,
                phase: 1,
                target: Some(AnatomicalTargetInput {
                    numbering_system: Some("universal"),
                    tooth: Some("19"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                }),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
    let plan_item_id = chart_summary::chart_summary(db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap()
        .items[0]
        .plan_item_id
        .clone();

    let cross_doc = referrals::create_outgoing_referral(
        db,
        &request("cross-doc", "cross-doc"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: Some(&plan_item_id),
            tooth: None,
            reason: "Root canal therapy",
            urgency: ReferralUrgency::Urgent,
            sent_on: None,
            document_ids: &[&other_doc_id],
            note_id: Some(&note_id),
            coverage_id: None,
            attach_active_coverage: true,
        },
    );
    assert!(matches!(
        cross_doc,
        Err(CommandError::Referral(ReferralError::UnknownDocument))
    ));

    let other_note_id = notes::add_note_revision(
        db,
        &request("other-note-19", "other-note-19"),
        &NewRevision::First {
            chart_id: OTHER_CHART,
            body: "Note on another chart",
        },
        &RevisionDetails {
            appointment_id: None,
            teeth: &["19"],
            reason: None,
        },
    )
    .unwrap();
    let cross_note = referrals::create_outgoing_referral(
        db,
        &request("cross-note-ref", "cross-note-ref"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: Some(&plan_item_id),
            tooth: None,
            reason: "Root canal therapy",
            urgency: ReferralUrgency::Urgent,
            sent_on: None,
            document_ids: &[&doc_id],
            note_id: Some(&other_note_id),
            coverage_id: None,
            attach_active_coverage: true,
        },
    );
    assert!(matches!(
        cross_note,
        Err(CommandError::Referral(ReferralError::UnknownNote))
    ));

    let ref_id = referrals::create_outgoing_referral(
        db,
        &request("create-ref-19", "create-ref-19"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: Some(&plan_item_id),
            tooth: None,
            reason: "Irreversible pulpitis, root canal therapy on #19",
            urgency: ReferralUrgency::Urgent,
            sent_on: None,
            document_ids: &[&doc_id],
            note_id: Some(&note_id),
            coverage_id: None,
            attach_active_coverage: true,
        },
    )
    .unwrap();

    let listed = referrals::list_outgoing_referrals(db, &READER, &books.chart_id).unwrap();
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(item.id, ref_id);
    assert_eq!(item.recipient_name, "Dr. Nadia Okafor");
    assert_eq!(item.recipient_specialty, "Endodontics");
    assert_eq!(item.tooth.as_deref(), Some("19"));
    assert_eq!(
        item.reason,
        "Irreversible pulpitis, root canal therapy on #19"
    );
    assert_eq!(item.urgency, ReferralUrgency::Urgent);
    assert_eq!(item.status, ReferralState::Sent);
    assert_eq!(item.note_id.as_deref(), Some(note_id.as_str()));
    assert_eq!(item.documents.len(), 1);
    assert_eq!(item.documents[0].document_id, doc_id);
    assert_eq!(item.documents[0].teeth, vec!["19"]);
    assert_eq!(item.coverage_id.as_deref(), Some(COVERAGE));
    assert_eq!(
        item.insurance_summary.as_deref(),
        Some("Delta Dental · PPO Premier · Member MEM-1900 · Group GRP-42")
    );
    assert_eq!(
        item.allowed_actions,
        vec![
            ReferralAction::Schedule,
            ReferralAction::Complete,
            ReferralAction::MarkLost
        ]
    );

    insert_user(db, CHART_ONLY_USER, "Chart Only");
    create_role(db, CHART_ONLY_ROLE, "Chart Only", &[Permission::ChartView]);
    assign_role(db, CHART_ONLY_USER, CHART_ONLY_ROLE, Some(PRAKARI_OFFICE));
    let chart_only = referrals::list_outgoing_referrals(
        db,
        &Reader {
            user_id: CHART_ONLY_USER,
        },
        &books.chart_id,
    )
    .unwrap();
    assert_eq!(chart_only[0].coverage_id, None);
    assert_eq!(chart_only[0].insurance_summary, None);

    let scheduled = referrals::update_outgoing_referral_status(
        db,
        &request("sched-ref-19", "sched-ref-19"),
        &books.chart_id,
        &OutgoingReferralStatusUpdate {
            referral_id: &ref_id,
            status: ReferralState::Scheduled,
            scheduled_on: Some(date("2026-11-10")),
        },
    )
    .unwrap();
    assert_eq!(scheduled, ReferralState::Scheduled);

    let after_sched = referrals::list_outgoing_referrals(db, &READER, &books.chart_id).unwrap();
    assert_eq!(after_sched[0].status, ReferralState::Scheduled);
    assert_eq!(after_sched[0].scheduled_on, Some(date("2026-11-10")));
    assert_eq!(
        after_sched[0].allowed_actions,
        vec![ReferralAction::Complete, ReferralAction::MarkLost]
    );

    let second_ref = referrals::create_outgoing_referral(
        db,
        &request("create-ref-lost", "create-ref-lost"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("30"),
            reason: "Second opinion on cracked molar",
            urgency: ReferralUrgency::Soon,
            sent_on: None,
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();
    let lost = referrals::update_outgoing_referral_status(
        db,
        &request("mark-lost", "mark-lost"),
        &books.chart_id,
        &OutgoingReferralStatusUpdate {
            referral_id: &second_ref,
            status: ReferralState::Lost,
            scheduled_on: None,
        },
    )
    .unwrap();
    assert_eq!(lost, ReferralState::Lost);
    let _ = saved;
}

#[test]
fn filing_specialist_report_closes_referral_updates_treatment_plan_and_records_existing_root_canal()
{
    let mut books = books();
    let share = Share::new();
    books.db.set_share_root(share.root.clone());
    let db = &books.db;
    insert_endo_code(db);
    let endo_id = add_endo_provider(db);

    let plan_command = request("plan-for-endo", "plan-for-endo");
    let _ = plans::add_chart_plan_items(
        db,
        &plan_command,
        &books.chart_id,
        "Endo plan",
        &[PlannedItem {
            procedure_code_id: ENDO_CODE,
            phase: 1,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("19"),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
        }],
    )
    .unwrap();
    let plan_item_id = chart_summary::chart_summary(db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap()
        .items[0]
        .plan_item_id
        .clone();
    let plan_cmd_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE idempotency_key = 'plan-for-endo'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    let ref_id = referrals::create_outgoing_referral(
        db,
        &request("send-endo-19", "send-endo-19"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: Some(&plan_item_id),
            tooth: Some("19"),
            reason: "Molar root canal #19",
            urgency: ReferralUrgency::Soon,
            sent_on: Some(date("2026-11-01")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();

    let undo_blocked = plans::undo_plan_entry(
        db,
        &request("undo-linked-plan", "undo-linked-plan"),
        &plan_cmd_id,
        "mistake",
    );
    assert!(matches!(
        undo_blocked,
        Err(CommandError::Clinical(
            ClinicalError::StreamChangedAfterCommand
        ))
    ));

    seed_other_chart(db);
    let other_report_doc_id = register_chart_doc(
        db,
        &share,
        OTHER_CHART,
        "other-endo-report.png",
        "reg-other-rep-19",
    );
    let cross_report_doc = referrals::file_specialist_report(
        db,
        &request("cross-report-doc", "cross-report-doc"),
        &books.chart_id,
        &SpecialistReport {
            referral_id: &ref_id,
            completed_on: date("2026-11-03"),
            report_summary: "Cross-chart report document must be refused.",
            report_document_id: Some(&other_report_doc_id),
        },
    );
    assert!(matches!(
        cross_report_doc,
        Err(CommandError::Referral(ReferralError::UnknownDocument))
    ));

    let report_doc_id = register_chart_doc(
        db,
        &share,
        &books.chart_id,
        "endo-report-19.png",
        "reg-rep-19",
    );
    let completed = referrals::file_specialist_report(
        db,
        &request("file-endo-report", "file-endo-report"),
        &books.chart_id,
        &SpecialistReport {
            referral_id: &ref_id,
            completed_on: date("2026-11-03"),
            report_summary: "Completed four-canal endodontic therapy on #19; ready for crown.",
            report_document_id: Some(&report_doc_id),
        },
    )
    .unwrap();
    assert_eq!(completed, ReferralState::Completed);

    let summary = chart_summary::chart_summary(db, &READER, &books.chart_id).unwrap();
    let plan_item = &summary.plan.as_ref().unwrap().items[0];
    assert_eq!(plan_item.specialist_completed_on, Some(date("2026-11-03")));
    assert_eq!(
        plan_item.specialist_completed_by.as_deref(),
        Some("Dr. Nadia Okafor")
    );
    assert!(plan_item.referred);
    assert!(plan_item.allowed_actions.is_empty());
    assert_eq!(summary.plan.as_ref().unwrap().unaccepted_cents, 0);

    assert!(
        chart_summary::bookable_plan_items(db, &READER, &books.chart_id, PRAKARI_OFFICE)
            .unwrap()
            .is_empty()
    );
    assert!(
        plans::open_planned_items(db, &READER, &books.chart_id)
            .unwrap()
            .is_empty()
    );

    let unrefer_refused = plans::set_plan_item_referred(
        db,
        &request("unrefer-done", "unrefer-done"),
        &plan_item_id,
        false,
    );
    assert!(matches!(
        unrefer_refused,
        Err(CommandError::Clinical(
            ClinicalError::PlanItemAlreadyCompleted
        ))
    ));

    let state =
        chart_state::chart_state(db, &READER, &books.chart_id, date("2026-11-03"), None).unwrap();
    let tooth19 = state
        .teeth
        .iter()
        .find(|tooth| tooth.tooth == "19")
        .unwrap();
    assert!(
        tooth19
            .layers
            .iter()
            .any(|layer| layer.kind == LayerKind::RootCanal)
    );
}

#[test]
fn referrals_worklist_lists_open_referrals_older_than_60_days_ordered_oldest_first_and_scopes_to_held_offices()
 {
    let books = books();
    let db = &books.db;
    insert_prakari_chicago_office(db);
    let endo_id = add_endo_provider(db);

    execute(
        db,
        "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Chicago', 'Patient')",
        [CHICAGO_PERSON],
    );
    execute(
        db,
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        [
            CHICAGO_PATIENT,
            CHICAGO_PERSON,
            PRAKARI_PRACTICE,
            PRAKARI_CHICAGO_OFFICE,
        ],
    );
    execute(
        db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
        [CHICAGO_CHART, CHICAGO_PATIENT],
    );

    let ref_60_days = referrals::create_outgoing_referral(
        db,
        &request("ref-60", "ref-60"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("18"),
            reason: "Exactly 60 days old",
            urgency: ReferralUrgency::Routine,
            sent_on: Some(date("2026-09-04")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();
    let ref_61_days = referrals::create_outgoing_referral(
        db,
        &request("ref-61", "ref-61"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("19"),
            reason: "61 days open",
            urgency: ReferralUrgency::Urgent,
            sent_on: Some(date("2026-09-03")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();
    let ref_90_days_sched = referrals::create_outgoing_referral(
        db,
        &request("ref-90", "ref-90"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("14"),
            reason: "90 days scheduled",
            urgency: ReferralUrgency::Soon,
            sent_on: Some(date("2026-08-05")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();
    referrals::update_outgoing_referral_status(
        db,
        &request("ref-90-sched", "ref-90-sched"),
        &books.chart_id,
        &OutgoingReferralStatusUpdate {
            referral_id: &ref_90_days_sched,
            status: ReferralState::Scheduled,
            scheduled_on: Some(date("2026-08-20")),
        },
    )
    .unwrap();
    let ref_95_completed = referrals::create_outgoing_referral(
        db,
        &request("ref-95-done", "ref-95-done"),
        &NewOutgoingReferral {
            chart_id: &books.chart_id,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("3"),
            reason: "Completed old referral",
            urgency: ReferralUrgency::Routine,
            sent_on: Some(date("2026-07-31")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();
    referrals::file_specialist_report(
        db,
        &request("ref-95-complete", "ref-95-complete"),
        &books.chart_id,
        &SpecialistReport {
            referral_id: &ref_95_completed,
            completed_on: date("2026-08-15"),
            report_summary: "Done",
            report_document_id: None,
        },
    )
    .unwrap();
    let ref_chicago_80 = referrals::create_outgoing_referral(
        db,
        &request("ref-chicago-80", "ref-chicago-80"),
        &NewOutgoingReferral {
            chart_id: CHICAGO_CHART,
            recipient_provider_id: &endo_id,
            referring_provider_id: PRAKARI_PROVIDER,
            plan_item_id: None,
            tooth: Some("30"),
            reason: "Chicago 80 days open",
            urgency: ReferralUrgency::Soon,
            sent_on: Some(date("2026-08-15")),
            document_ids: &[],
            note_id: None,
            coverage_id: None,
            attach_active_coverage: false,
        },
    )
    .unwrap();

    let all = catalog::run_report(db, &READER, "referrals", &ReportRequest::default()).unwrap();
    let keys: Vec<&str> = all.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            ref_90_days_sched.as_str(),
            ref_chicago_80.as_str(),
            ref_61_days.as_str()
        ]
    );
    assert!(!keys.contains(&ref_60_days.as_str()));
    assert_eq!(all.rows[0].cells[6], Cell::Text("Scheduled".to_string()));
    assert_eq!(all.rows[0].cells[8], Cell::Number(90));
    assert_eq!(all.rows[2].cells[3], Cell::Text("#19".to_string()));
    assert_eq!(all.rows[2].cells[8], Cell::Number(61));
    assert_eq!(
        all.rows[2].patient_id.as_deref(),
        Some(books.patient_id.as_str())
    );

    insert_user(db, DENVER_ONLY_USER, "Denver Only");
    create_role(
        db,
        DENVER_ONLY_ROLE,
        "Denver Schedule",
        &[Permission::ScheduleView],
    );
    assign_role(db, DENVER_ONLY_USER, DENVER_ONLY_ROLE, Some(PRAKARI_OFFICE));
    let denver_only = catalog::run_report(
        db,
        &Reader {
            user_id: DENVER_ONLY_USER,
        },
        "referrals",
        &ReportRequest::default(),
    )
    .unwrap();
    let denver_keys: Vec<&str> = denver_only
        .rows
        .iter()
        .map(|row| row.key.as_str())
        .collect();
    assert_eq!(
        denver_keys,
        vec![ref_90_days_sched.as_str(), ref_61_days.as_str()]
    );

    insert_user(db, NO_SCHEDULE_USER, "No Schedule");
    create_role(
        db,
        NO_SCHEDULE_ROLE,
        "Patient Only",
        &[Permission::PatientView],
    );
    assign_role(db, NO_SCHEDULE_USER, NO_SCHEDULE_ROLE, Some(PRAKARI_OFFICE));
    let denied = catalog::run_report(
        db,
        &Reader {
            user_id: NO_SCHEDULE_USER,
        },
        "referrals",
        &ReportRequest::default(),
    );
    assert!(matches!(denied, Err(ReportError::NotFound)));
    let denied_rows: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'referrals' AND outcome = 'denied'",
            [NO_SCHEDULE_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 1);
}

#[test]
fn incoming_referral_at_registration_records_structured_source_allows_consult_report_and_counts_in_new_patients_report()
 {
    let books = books();
    let db = &books.db;
    let (dentist_provider_id, source_id) = add_referring_dentist(db);

    let registered_direct = registration::register_patient(
        db,
        &request("reg-incoming-direct", "reg-incoming-direct"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Elena",
                last_name: "Park",
                birth_date: NaiveDate::from_ymd_opt(1985, 4, 15),
                mobile_phone: Some("3035550111"),
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: Some(&dentist_provider_id),
            incoming_referral_reason: Some("Implant consultation #14"),
        },
    )
    .unwrap();

    let registered_via_source = registration::register_patient(
        db,
        &request("reg-incoming-source", "reg-incoming-source"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "David",
                last_name: "Cho",
                birth_date: NaiveDate::from_ymd_opt(1980, 9, 20),
                mobile_phone: Some("3035550112"),
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: Some(&source_id),
            referral_note: Some("Implant consultation #30"),
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();

    let reg_view = registration::registration_view(db, &READER, &registered_direct.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        reg_view.referral.as_ref().map(|r| r.source_id.as_str()),
        Some(source_id.as_str())
    );
    assert_eq!(
        reg_view.referral.as_ref().map(|r| r.source.as_str()),
        Some("Dr. Samuel Reyes (General Dentistry)")
    );
    assert_eq!(reg_view.incoming_referrals.len(), 1);
    let incoming_id = reg_view.incoming_referrals[0].id.clone();
    assert_eq!(
        reg_view.incoming_referrals[0].referring_provider_name,
        "Dr. Samuel Reyes"
    );
    assert_eq!(
        reg_view.incoming_referrals[0].reason.as_deref(),
        Some("Implant consultation #14")
    );
    assert_eq!(reg_view.incoming_referrals[0].consult_report_sent_on, None);

    let via_source_list =
        referrals::list_incoming_referrals(db, &READER, &registered_via_source.patient_id).unwrap();
    assert_eq!(via_source_list.len(), 1);
    assert_eq!(
        via_source_list[0].referring_provider_id,
        dentist_provider_id
    );

    let sent_on = referrals::send_consult_report(
        db,
        &request("send-consult-1", "send-consult-1"),
        &registered_direct.patient_id,
        &ConsultReport {
            incoming_referral_id: &incoming_id,
            summary: "Patient evaluated; adequate bone volume for single implant at #14.",
            sent_on: None,
        },
    )
    .unwrap();
    assert_eq!(sent_on, date("2026-11-03"));

    let duplicate_consult = referrals::send_consult_report(
        db,
        &request("send-consult-2", "send-consult-2"),
        &registered_direct.patient_id,
        &ConsultReport {
            incoming_referral_id: &incoming_id,
            summary: "Duplicate send",
            sent_on: None,
        },
    );
    assert!(matches!(
        duplicate_consult,
        Err(CommandError::Referral(
            ReferralError::ConsultReportAlreadySent
        ))
    ));

    let after_consult =
        referrals::list_incoming_referrals(db, &READER, &registered_direct.patient_id).unwrap();
    assert_eq!(
        after_consult[0].consult_report_sent_on,
        Some(date("2026-11-03"))
    );
    assert_eq!(
        after_consult[0].consult_report_summary.as_deref(),
        Some("Patient evaluated; adequate bone volume for single implant at #14.")
    );

    create_role(
        db,
        "01JA0000000000000000009140",
        "Flow",
        &[Permission::ScheduleFlow],
    );
    assign_role(
        db,
        PRAKARI_ACTOR,
        "01JA0000000000000000009140",
        Some(PRAKARI_OFFICE),
    );
    insert_prakari_operatory(db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(db, PRAKARI_PROVIDER, PRAKARI_OFFICE, "2026-01-01", None);
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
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
                provider_id: None,
                operatory_id: Some(PRAKARI_OPERATORY),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }

    for (key, patient_id, start, end) in [
        (
            "visit-elena",
            &registered_direct.patient_id,
            "2026-11-03T09:00:00",
            "2026-11-03T10:00:00",
        ),
        (
            "visit-david",
            &registered_via_source.patient_id,
            "2026-11-03T10:00:00",
            "2026-11-03T11:00:00",
        ),
    ] {
        let visit = LocalRange {
            starts_local: Some(start),
            ends_local: Some(end),
            start_utc_offset: None,
            end_utc_offset: None,
        };
        let booked = schedule::book_appointment(
            db,
            &request(&format!("{key}-book"), &format!("{key}-book")),
            &NewAppointment {
                patient_id,
                office_id: PRAKARI_OFFICE,
                visit,
                operatory: Some(ResourceSegment {
                    resource_id: PRAKARI_OPERATORY,
                    range: visit,
                }),
                dentist: Some(ResourceSegment {
                    resource_id: PRAKARI_PROVIDER,
                    range: visit,
                }),
                hygienist: None,
                appointment_type_id: None,
            },
        )
        .unwrap();
        let appt_id = &booked.appointment_id;
        schedule::mark_arrived(
            db,
            &request(&format!("{key}-arr"), &format!("{key}-arr")),
            appt_id,
        )
        .unwrap();
        schedule::seat_patient(
            db,
            &request(&format!("{key}-seat"), &format!("{key}-seat")),
            appt_id,
        )
        .unwrap();
        schedule::check_out(
            db,
            &request(&format!("{key}-out"), &format!("{key}-out")),
            appt_id,
        )
        .unwrap();
    }

    let report = catalog::run_report(
        db,
        &READER,
        "new_patients",
        &ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let row = report
        .rows
        .iter()
        .find(|row| row.key == source_id)
        .expect("referring dentist source row in new_patients report");
    assert_eq!(
        row.cells[0],
        Cell::Text("Dr. Samuel Reyes (General Dentistry)".to_string())
    );
    assert_eq!(row.cells[1], Cell::Number(2));

    let drilled = catalog::run_report(
        db,
        &READER,
        "new_patients",
        &ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            drill: Some(format!("source:{source_id}")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(drilled.rows.len(), 2);

    referrals::record_incoming_referral(
        db,
        &request("record-inc-existing", "record-inc-existing"),
        &referrals::NewIncomingReferral {
            patient_id: &books.patient_id,
            referring_provider_id: &dentist_provider_id,
            reason: Some("Second opinion consult"),
            received_on: None,
        },
    )
    .unwrap();
    let audit_change_after: String = db
        .conn()
        .query_row(
            "SELECT new_value FROM audit_change \
             WHERE field = 'referral_source_id' \
             ORDER BY command_id DESC, position DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_change_after, source_id);

    referrals::set_referral_provider(
        db,
        &request("switch-provider-outgoing", "switch-provider-outgoing"),
        &ReferralProviderInput {
            id: Some(&dentist_provider_id),
            name: "Dr. Samuel Reyes",
            specialty: "General Dentistry",
            practice_name: Some("Harbor Family Dental"),
            phone: Some("555-0148"),
            email: Some("reyes@harbordental.example"),
            direction: ReferralDirection::Outgoing,
            retired: false,
        },
    )
    .unwrap();
    let retired_source: bool = db
        .conn()
        .query_row(
            "SELECT retired FROM referral_source WHERE id = ?1",
            [&source_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(retired_source);
}
