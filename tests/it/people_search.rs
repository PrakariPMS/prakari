use crate::common::*;
use chrono::NaiveDateTime;
use prakari::commands::CommandError;
use prakari::dates::parse_local_datetime;
use prakari::lists::NextVisit;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson, PatientView, PeopleHit, PeopleTextQuery};
use prakari::permissions::Permission;
use prakari::schedule::{self, NewAppointment};

const TECHNICIAN: &str = "01JA0000000000000000000911";
const LIMITED_MATCHES: usize = 50;

#[test]
fn people_search_limit_defaults_to_twenty_and_caps_at_fifty() {
    assert_eq!(patients::people_search_limit(None), 20);
    assert_eq!(patients::people_search_limit(Some(1)), 1);
    assert_eq!(patients::people_search_limit(Some(50)), 50);
    assert_eq!(patients::people_search_limit(Some(51)), 50);
    assert_eq!(patients::people_search_limit(Some(0)), 1);
}

#[test]
fn people_search_matches_a_patient_by_name_without_regard_to_case() {
    let books = books();
    let (patient_id, person_id) =
        born_patient(&books.db, "mara", "Mara", "Quint", Some(date("1990-12-10")));
    born_patient(&books.db, "owen", "Owen", "Blake", None);
    let found = search(&books.db, "  mArA Qu ", 20);
    assert_eq!(
        found,
        vec![hit(
            &person_id,
            &patient_id,
            &office_chart(&books.db, &patient_id),
            "Mara Quint",
            None,
            Some(date("1990-12-10")),
            None,
        )]
    );
    assert_eq!(search(&books.db, "QUINT", 20).len(), 1);
    assert!(search(&books.db, "zzz", 20).is_empty());
    assert!(search(&books.db, "%", 20).is_empty());
}

#[test]
fn people_search_matches_a_patient_by_chart_number() {
    let books = books();
    let (patient_id, person_id) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    born_patient(&books.db, "mara", "Mara", "Quint", None);
    set_chart_number(&books.db, &patient_id, "ZX-9");
    let found = search(&books.db, "zx-9", 20);
    assert_eq!(
        found,
        vec![hit(
            &person_id,
            &patient_id,
            &office_chart(&books.db, &patient_id),
            "Owen Blake",
            Some("ZX-9".to_string()),
            None,
            None,
        )]
    );
    assert_eq!(search(&books.db, "ZX", 20)[0].patient_id, patient_id);
    assert!(
        search(&books.db, "quint", 20)
            .iter()
            .all(|found| found.patient_id != patient_id)
    );
}

#[test]
fn people_search_next_visit_is_the_earliest_open_future_visit() {
    let books = books();
    let (patient_id, person_id) = born_patient(&books.db, "ivy", "Ivy", "Next", None);
    book_visit(
        &books.db,
        "past",
        &patient_id,
        "2026-11-03T08:00:00",
        "2026-11-03T09:00:00",
    );
    let no_show = book_visit(
        &books.db,
        "no-show",
        &patient_id,
        "2026-11-03T22:00:00",
        "2026-11-03T23:00:00",
    );
    let cancelled = book_visit(
        &books.db,
        "cancelled",
        &patient_id,
        "2026-11-05T09:00:00",
        "2026-11-05T10:00:00",
    );
    let chosen = book_visit(
        &books.db,
        "chosen",
        &patient_id,
        "2026-11-06T09:00:00",
        "2026-11-06T10:00:00",
    );
    book_visit(
        &books.db,
        "later",
        &patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    );
    schedule::mark_no_show(
        &books.db,
        &request("mark-no-show", "mark-no-show"),
        &no_show,
    )
    .unwrap();
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-visit", "cancel-visit"),
        &cancelled,
    )
    .unwrap();
    let found = search(&books.db, "ivy", 20);
    assert_eq!(
        found,
        vec![hit(
            &person_id,
            &patient_id,
            &office_chart(&books.db, &patient_id),
            "Ivy Next",
            None,
            None,
            Some(NextVisit {
                appointment_id: chosen,
                office_id: PRAKARI_OFFICE.to_string(),
                date: date("2026-11-06"),
                starts_local: wall("2026-11-06T09:00:00"),
            }),
        )]
    );
}

#[test]
fn people_search_next_visit_includes_a_visit_that_starts_now() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "ned", "Ned", "Now", None);
    let starting_now = book_visit(
        &books.db,
        "now",
        &patient_id,
        "2026-11-03T19:00:00",
        "2026-11-03T20:00:00",
    );
    book_visit(
        &books.db,
        "later",
        &patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    );
    let found = search(&books.db, "ned", 20);
    assert_eq!(
        found[0]
            .next_visit
            .as_ref()
            .map(|visit| visit.appointment_id.as_str()),
        Some(starting_now.as_str())
    );
    assert_eq!(
        found[0].next_visit.as_ref().map(|visit| visit.date),
        Some(date("2026-11-03"))
    );
}

#[test]
fn people_search_next_visit_is_null_for_a_past_visit_a_closed_visit_or_no_visit() {
    let books = books();
    let (past_id, _) = born_patient(&books.db, "pam", "Pam", "Quiet", None);
    book_visit(
        &books.db,
        "past",
        &past_id,
        "2026-11-03T08:00:00",
        "2026-11-03T09:00:00",
    );
    let cancelled_id = born_patient(&books.db, "quinn", "Quinn", "Quiet", None).0;
    let cancelled = book_visit(
        &books.db,
        "cancelled",
        &cancelled_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-quiet", "cancel-quiet"),
        &cancelled,
    )
    .unwrap();
    let no_show_id = born_patient(&books.db, "ned", "Ned", "Quiet", None).0;
    let no_show = book_visit(
        &books.db,
        "no-show",
        &no_show_id,
        "2026-11-03T22:00:00",
        "2026-11-03T23:00:00",
    );
    schedule::mark_no_show(
        &books.db,
        &request("no-show-quiet", "no-show-quiet"),
        &no_show,
    )
    .unwrap();
    born_patient(&books.db, "una", "Una", "Quiet", None);
    let found = search(&books.db, "quiet", 20);
    assert_eq!(found.len(), 4);
    assert!(found.iter().all(|person| person.next_visit.is_none()));
}

#[test]
fn people_search_writes_one_read_audit_for_each_returned_patient() {
    let books = books();
    let (first_id, first_person) = born_patient(&books.db, "search-ada", "Ada", "Shared", None);
    let (second_id, second_person) =
        born_patient(&books.db, "search-grace", "Grace", "Shared", None);
    let commands_before = count(&books.db, "command");
    let found = search(&books.db, "shared", 20);
    assert_eq!(
        found
            .iter()
            .map(|person| person.patient_id.as_str())
            .collect::<Vec<_>>(),
        [first_id.as_str(), second_id.as_str()]
    );
    assert_eq!(
        success_audits(&books.db),
        vec![
            (first_person, Some(first_id), "person".to_string(), None),
            (second_person, Some(second_id), "person".to_string(), None),
        ]
    );
    assert_eq!(count(&books.db, "command"), commands_before);
    search(&books.db, "nobody", 20);
    assert_eq!(success_audits(&books.db).len(), 2);
}

#[test]
fn people_search_does_not_audit_a_match_past_the_limit() {
    let books = books();
    born_patient(&books.db, "amy", "Amy", "Capped", None);
    born_patient(&books.db, "bea", "Bea", "Capped", None);
    let found = search(&books.db, "capped", 1);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].display_name, "Amy Capped");
    assert_eq!(success_audits(&books.db).len(), 1);
    assert_eq!(
        success_audits(&books.db)[0].1.as_deref(),
        Some(found[0].patient_id.as_str())
    );
}

#[test]
fn people_search_returns_at_most_fifty_matches() {
    let books = books();
    for index in 0..=LIMITED_MATCHES {
        born_patient(
            &books.db,
            &format!("p{index:02}"),
            &format!("P{index:02}"),
            "Limitcase",
            None,
        );
    }
    let found = search(&books.db, "limitcase", 100);
    assert_eq!(found.len(), LIMITED_MATCHES);
    assert_eq!(found[0].display_name, "P00 Limitcase");
    assert_eq!(found[LIMITED_MATCHES - 1].display_name, "P49 Limitcase");
    assert_eq!(success_audits(&books.db).len(), LIMITED_MATCHES);
    assert_eq!(search(&books.db, "p50", 20).len(), 1);
}

#[test]
fn people_search_hides_entered_in_error_records_and_a_person_who_is_not_a_patient() {
    let books = books();
    let (hidden_patient, _) = born_patient(&books.db, "hidden-patient", "Hidden", "Patient", None);
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [hidden_patient],
    );
    let (hidden_person_patient, hidden_person) =
        born_patient(&books.db, "hidden-person", "Hidden", "Person", None);
    execute(
        &books.db,
        "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
        [&hidden_person],
    );
    let _ = hidden_person_patient;
    patients::create_person(
        &books.db,
        &request("guest", "guest"),
        &NewPerson {
            first_name: "Rita",
            last_name: "Guest",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    assert!(search(&books.db, "hidden", 20).is_empty());
    assert!(search(&books.db, "guest", 20).is_empty());
    assert!(success_audits(&books.db).is_empty());
}

#[test]
fn people_search_without_patient_view_is_forbidden_and_audits_the_denial() {
    let books = books();
    born_patient(&books.db, "search-ada", "Ada", "Lovelace", None);
    insert_user_with_template(&books.db, TECHNICIAN, "Technical Support", "it");
    let outcome = patients::search_matching_people(
        &books.db,
        &prakari::commands::Reader {
            user_id: TECHNICIAN,
        },
        &PeopleTextQuery {
            text: "ada",
            limit: 20,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    let denied: (String, String, String, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, permission FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'denied'",
            [TECHNICIAN],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "search_people".to_string(),
            "query".to_string(),
            "search_people".to_string(),
            None,
            "patient.view".to_string()
        )
    );
    assert!(success_audits(&books.db).is_empty());
}

#[test]
fn patient_by_id_returns_that_patients_name_chart_number_home_office_and_chart() {
    let books = books();
    let (other_patient, _) = born_patient(&books.db, "mara", "Mara", "Quint", None);
    set_chart_number(&books.db, &other_patient, "AA-1");
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    set_chart_number(&books.db, &patient_id, "ZX-9");
    let found = patients::patient_by_id(&books.db, &READER, &patient_id).unwrap();
    assert_eq!(
        found,
        Some(PatientView {
            patient_id: patient_id.clone(),
            display_name: "Owen Blake".to_string(),
            chart_number: Some("ZX-9".to_string()),
            home_office_id: PRAKARI_OFFICE.to_string(),
            chart_id: Some(office_chart(&books.db, &patient_id)),
            merged_into_patient_id: None,
            merged_into_display_name: None,
        })
    );
}

#[test]
fn patient_by_id_returns_the_first_inserted_of_two_chart_numbers() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    set_chart_number(&books.db, &patient_id, "ZX-9");
    set_chart_number(&books.db, &patient_id, "AA-2");
    let found = patients::patient_by_id(&books.db, &READER, &patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(found.chart_number, Some("ZX-9".to_string()));
}

#[test]
fn patient_by_id_without_a_chart_number_has_none() {
    let books = books();
    let (other_patient, _) = born_patient(&books.db, "mara", "Mara", "Quint", None);
    set_chart_number(&books.db, &other_patient, "AA-1");
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    let found = patients::patient_by_id(&books.db, &READER, &patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(found.chart_number, None);
}

#[test]
fn patient_by_id_is_none_for_an_unknown_or_entered_in_error_patient() {
    let books = books();
    let (hidden_patient, _) = born_patient(&books.db, "hidden", "Hidden", "Patient", None);
    assert!(
        patients::patient_by_id(&books.db, &READER, &hidden_patient)
            .unwrap()
            .is_some()
    );
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&hidden_patient],
    );
    assert_eq!(
        patients::patient_by_id(&books.db, &READER, &hidden_patient).unwrap(),
        None
    );
    assert_eq!(
        patients::patient_by_id(&books.db, &READER, "01JA0000000000000000000999").unwrap(),
        None
    );
}

#[test]
fn patient_by_id_is_none_for_an_entered_in_error_person_with_an_active_patient() {
    let books = books();
    let (patient_id, person_id) = born_patient(&books.db, "hidden", "Hidden", "Person", None);
    execute(
        &books.db,
        "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
        [&person_id],
    );
    assert_eq!(
        patients::patient_by_id(&books.db, &READER, &patient_id).unwrap(),
        None
    );
    let audited: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'patient_by_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited, 0);
}

#[test]
fn patient_by_id_forbidden_for_an_entered_in_error_patient_audits_one_denied_row_naming_it() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "hidden", "Hidden", "Patient", None);
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&patient_id],
    );
    insert_user_with_template(&books.db, TECHNICIAN, "Technical Support", "it");
    let outcome = patients::patient_by_id(
        &books.db,
        &prakari::commands::Reader {
            user_id: TECHNICIAN,
        },
        &patient_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    let rows: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT outcome, target_id, patient_id FROM audit_event \
             WHERE user_id = ?1 AND action = 'patient_by_id'",
        )
        .unwrap()
        .query_map([TECHNICIAN], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        vec![("denied".to_string(), patient_id.clone(), Some(patient_id))]
    );
}

#[test]
fn patient_by_id_forbidden_answers_the_same_for_an_unknown_malformed_and_existing_id() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    insert_user_with_template(&books.db, TECHNICIAN, "Technical Support", "it");
    let reader = prakari::commands::Reader {
        user_id: TECHNICIAN,
    };
    for id in [patient_id.as_str(), "01JA0000000000000000000999", "x"] {
        assert!(matches!(
            patients::patient_by_id(&books.db, &reader, id),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
    }
    let denied: Vec<(String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT outcome, patient_id FROM audit_event \
             WHERE user_id = ?1 AND action = 'patient_by_id' ORDER BY position",
        )
        .unwrap()
        .query_map([TECHNICIAN], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied,
        vec![
            ("denied".to_string(), Some(patient_id)),
            ("denied".to_string(), None),
            ("denied".to_string(), None),
        ]
    );
}

#[test]
fn patient_by_id_audits_one_read_with_the_patient_as_the_target() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    patients::patient_by_id(&books.db, &READER, &patient_id).unwrap();
    let audits: Vec<(String, String, String, Option<String>, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome FROM audit_event \
             WHERE action = 'patient_by_id' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        audits,
        vec![(
            "patient_by_id".to_string(),
            "patient".to_string(),
            patient_id.clone(),
            Some(patient_id),
            "success".to_string()
        )]
    );
}

#[test]
fn patient_by_id_without_patient_view_is_forbidden_and_audits_the_denial_for_that_patient() {
    let books = books();
    let (patient_id, _) = born_patient(&books.db, "owen", "Owen", "Blake", None);
    insert_user_with_template(&books.db, TECHNICIAN, "Technical Support", "it");
    let outcome = patients::patient_by_id(
        &books.db,
        &prakari::commands::Reader {
            user_id: TECHNICIAN,
        },
        &patient_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    let denied: (String, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT outcome, patient_id, permission FROM audit_event \
             WHERE user_id = ?1 AND action = 'patient_by_id'",
            [TECHNICIAN],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "denied".to_string(),
            Some(patient_id),
            "patient.view".to_string()
        )
    );
}

fn search(db: &prakari::db::Db, text: &str, limit: u32) -> Vec<PeopleHit> {
    patients::search_matching_people(db, &READER, &PeopleTextQuery { text, limit }).unwrap()
}

fn born_patient(
    db: &prakari::db::Db,
    key: &str,
    first_name: &str,
    last_name: &str,
    birth_date: Option<chrono::NaiveDate>,
) -> (String, String) {
    let person_id = patients::create_person(
        db,
        &request(&format!("{key}-person"), key),
        &NewPerson {
            first_name,
            last_name,
            birth_date,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &request(&format!("{key}-patient"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    (patient_id, person_id)
}

fn set_chart_number(db: &prakari::db::Db, patient_id: &str, chart_number: &str) {
    execute(
        db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('practice', 'chart_number', ?1, ?2)",
        (chart_number, patient_id),
    );
}

fn book_visit(
    db: &prakari::db::Db,
    key: &str,
    patient_id: &str,
    starts: &'static str,
    ends: &'static str,
) -> String {
    schedule::book_appointment(
        db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: LocalRange {
                starts_local: Some(starts),
                ends_local: Some(ends),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn office_chart(db: &prakari::db::Db, patient_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM chart \
             WHERE patient_id = ?1 AND role = 'office' AND record_state = 'active'",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn hit(
    person_id: &str,
    patient_id: &str,
    chart_id: &str,
    display_name: &str,
    chart_number: Option<String>,
    birth_date: Option<chrono::NaiveDate>,
    next_visit: Option<NextVisit>,
) -> PeopleHit {
    PeopleHit {
        person_id: person_id.to_string(),
        patient_id: patient_id.to_string(),
        chart_id: Some(chart_id.to_string()),
        display_name: display_name.to_string(),
        chart_number,
        birth_date,
        next_visit,
        next_visit_withheld: false,
    }
}

fn wall(text: &str) -> NaiveDateTime {
    parse_local_datetime(text).unwrap()
}

fn count(db: &prakari::db::Db, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn success_audits(db: &prakari::db::Db) -> Vec<(String, Option<String>, String, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT target_id, patient_id, target_table, command_id FROM audit_event \
             WHERE action = 'search_people' AND outcome = 'success' ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn people_search_repeated_text_and_exact_search_share_the_first_audit() {
    let books = books();
    let (patient, person) = born_patient(&books.db, "repeat", "Repeat", "Reader", None);
    search(&books.db, "repeat", 20);
    search(&books.db, "repeat", 20);
    patients::search_people(
        &books.db,
        &READER,
        &patients::PersonQuery {
            first_name: "Repeat",
            last_name: "Reader",
            birth_date: None,
        },
    )
    .unwrap();
    patients::search_people(
        &books.db,
        &READER,
        &patients::PersonQuery {
            first_name: "Repeat",
            last_name: "Reader",
            birth_date: None,
        },
    )
    .unwrap();
    assert_eq!(
        success_audits(&books.db),
        vec![(person, Some(patient), "person".to_string(), None)]
    );
}

#[test]
fn people_search_denied_repeatedly_writes_every_denial() {
    let books = books();
    insert_user_with_template(&books.db, TECHNICIAN, "Technical Support", "it");
    for _ in 0..2 {
        assert!(matches!(
            patients::search_matching_people(
                &books.db,
                &prakari::commands::Reader {
                    user_id: TECHNICIAN
                },
                &PeopleTextQuery {
                    text: "ada",
                    limit: 20
                }
            ),
            Err(CommandError::Forbidden {
                permission: Permission::PatientView
            })
        ));
    }
    let rows: Vec<(String, Option<String>, String)> = books.db.conn().prepare("SELECT outcome, patient_id, permission FROM audit_event WHERE action = 'search_people' ORDER BY position").unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(
        rows,
        vec![("denied".to_string(), None, "patient.view".to_string()); 2]
    );
}

const ACCOUNTANT_READER: &str = "01JA0000000000000000000912";
const CHICAGO_FRONT_DESK: &str = "01JA0000000000000000000913";
const ALL_OFFICES_FRONT_DESK: &str = "01JA0000000000000000000914";

struct Pair {
    booked: String,
    unbooked: String,
    visit_id: String,
}

fn booked_and_unbooked(books: &Books) -> Pair {
    let (booked, _) = born_patient(&books.db, "booked", "Bea", "Shared", None);
    let (unbooked, _) = born_patient(&books.db, "unbooked", "Una", "Shared", None);
    let visit_id = book_visit(
        &books.db,
        "future",
        &booked,
        "2026-11-06T09:00:00",
        "2026-11-06T10:00:00",
    );
    Pair {
        booked,
        unbooked,
        visit_id,
    }
}

fn search_as(books: &Books, user_id: &str) -> Vec<PeopleHit> {
    patients::search_matching_people(
        &books.db,
        &prakari::commands::Reader { user_id },
        &PeopleTextQuery {
            text: "shared",
            limit: 20,
        },
    )
    .unwrap()
}

fn row_of<'a>(found: &'a [PeopleHit], patient_id: &str) -> &'a PeopleHit {
    found
        .iter()
        .find(|person| person.patient_id == patient_id)
        .unwrap()
}

fn accountant(books: &Books) {
    insert_user_with_template(&books.db, ACCOUNTANT_READER, "Outside Accountant", "acc");
}

fn desk_at(books: &Books, user_id: &str, office: Option<&str>) {
    insert_user(&books.db, user_id, "Front desk");
    assign_template(&books.db, user_id, "fd", office);
}

#[test]
fn people_search_withholds_the_next_visit_from_a_reader_who_lacks_schedule_view() {
    let books = books();
    let pair = booked_and_unbooked(&books);
    accountant(&books);
    let found = search_as(&books, ACCOUNTANT_READER);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|person| person.next_visit.is_none()));
    assert!(row_of(&found, &pair.booked).next_visit_withheld);
}

#[test]
fn people_search_returns_the_booked_next_visit_to_a_reader_with_schedule_view() {
    let books = books();
    let pair = booked_and_unbooked(&books);
    desk_at(&books, ALL_OFFICES_FRONT_DESK, None);
    let found = search_as(&books, ALL_OFFICES_FRONT_DESK);
    let booked = row_of(&found, &pair.booked);
    assert_eq!(
        booked.next_visit,
        Some(NextVisit {
            appointment_id: pair.visit_id,
            office_id: PRAKARI_OFFICE.to_string(),
            date: date("2026-11-06"),
            starts_local: wall("2026-11-06T09:00:00"),
        })
    );
    assert!(!booked.next_visit_withheld);
    let unbooked = row_of(&found, &pair.unbooked);
    assert_eq!(unbooked.next_visit, None);
    assert!(!unbooked.next_visit_withheld);
}

#[test]
fn people_search_withholds_a_visit_from_a_reader_who_holds_schedule_view_only_at_another_office() {
    let books = books();
    let pair = booked_and_unbooked(&books);
    insert_prakari_chicago_office(&books.db);
    desk_at(&books, CHICAGO_FRONT_DESK, Some(PRAKARI_CHICAGO_OFFICE));
    let found = search_as(&books, CHICAGO_FRONT_DESK);
    let booked = row_of(&found, &pair.booked);
    assert_eq!(booked.next_visit, None);
    assert!(booked.next_visit_withheld);
    assert!(row_of(&found, &pair.unbooked).next_visit_withheld);
}

#[test]
fn people_search_shows_a_visit_to_a_reader_who_holds_schedule_view_at_the_visits_office_only() {
    let books = books();
    let pair = booked_and_unbooked(&books);
    insert_prakari_chicago_office(&books.db);
    desk_at(&books, CHICAGO_FRONT_DESK, Some(PRAKARI_OFFICE));
    let found = search_as(&books, CHICAGO_FRONT_DESK);
    let booked = row_of(&found, &pair.booked);
    assert_eq!(
        booked
            .next_visit
            .as_ref()
            .map(|visit| visit.appointment_id.as_str()),
        Some(pair.visit_id.as_str())
    );
    assert!(!booked.next_visit_withheld);
}

#[test]
fn one_search_returns_a_shown_and_a_withheld_row() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let (shown_patient, _) = born_patient(&books.db, "shown", "Ada", "Shared", None);
    let (withheld_patient, _) = born_patient(&books.db, "withheld", "Grace", "Shared", None);
    let shown_visit = book_visit(
        &books.db,
        "shown-visit",
        &shown_patient,
        "2026-11-06T09:00:00",
        "2026-11-06T10:00:00",
    );
    let withheld_visit = book_visit(
        &books.db,
        "withheld-visit",
        &withheld_patient,
        "2026-11-07T11:00:00",
        "2026-11-07T12:00:00",
    );
    execute(
        &books.db,
        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &withheld_visit],
    );
    desk_at(&books, CHICAGO_FRONT_DESK, Some(PRAKARI_OFFICE));
    let found = search_as(&books, CHICAGO_FRONT_DESK);
    assert_eq!(found.len(), 2);
    let shown = row_of(&found, &shown_patient);
    assert_eq!(
        shown.next_visit,
        Some(NextVisit {
            appointment_id: shown_visit,
            office_id: PRAKARI_OFFICE.to_string(),
            date: date("2026-11-06"),
            starts_local: wall("2026-11-06T09:00:00"),
        })
    );
    assert!(!shown.next_visit_withheld);
    let withheld = row_of(&found, &withheld_patient);
    assert_eq!(withheld.next_visit, None);
    assert!(withheld.next_visit_withheld);
}

#[test]
fn people_search_rows_differ_between_readers_only_in_the_visit_fields() {
    let books = books();
    booked_and_unbooked(&books);
    accountant(&books);
    desk_at(&books, ALL_OFFICES_FRONT_DESK, None);
    let strip = |mut rows: Vec<PeopleHit>| {
        for row in &mut rows {
            row.next_visit = None;
            row.next_visit_withheld = false;
        }
        rows
    };
    let seen = strip(search_as(&books, ALL_OFFICES_FRONT_DESK));
    assert_eq!(seen.len(), 2);
    assert_eq!(strip(search_as(&books, ACCOUNTANT_READER)), seen);
}

#[test]
fn people_search_audits_the_same_rows_for_a_reader_without_schedule_view() {
    let books = books();
    booked_and_unbooked(&books);
    accountant(&books);
    desk_at(&books, ALL_OFFICES_FRONT_DESK, None);
    let audits_for = |user_id: &str| -> Vec<(String, Option<String>, String, Option<String>)> {
        search_as(&books, user_id);
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT target_id, patient_id, target_table, command_id FROM audit_event \
                 WHERE action = 'search_people' AND outcome = 'success' AND user_id = ?1 \
                 ORDER BY position",
            )
            .unwrap();
        statement
            .query_map([user_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let accountant_audits = audits_for(ACCOUNTANT_READER);
    assert_eq!(accountant_audits.len(), 2);
    assert_eq!(audits_for(ALL_OFFICES_FRONT_DESK), accountant_audits);
}

#[test]
fn patient_detail_read_twice_writes_two_success_rows() {
    let books = books();
    for _ in 0..2 {
        patients::patient_by_id(&books.db, &READER, &books.patient_id).unwrap();
    }
    let rows: Vec<(String, String)> = books.db.conn().prepare("SELECT patient_id, outcome FROM audit_event WHERE action = 'patient_by_id' ORDER BY position").unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(
        rows,
        vec![(books.patient_id.clone(), "success".to_string()); 2]
    );
}
