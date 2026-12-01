use std::collections::BTreeSet;

use crate::common::*;
use chrono::NaiveDate;
use prakari::commands::{CommandError, CommandRequest};
use prakari::local_time::{self, LocalRange};
use prakari::organization::{self, ProviderRole};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::schedule::{
    self, BookingError, BookingOpeningsQuery, BookingProviderQuery, ExamDentistChoice,
    ListedProvider, NewAppointment, ProviderChoice, ReservationConflict, ReservationRole,
    ResourceSegment, TypedBooking,
};

const ANN: &str = "01JA00000000000000000000A1";
const BEA: &str = "01JA00000000000000000000A2";
const CLEO: &str = "01JA00000000000000000000A3";
const DEE: &str = "01JA00000000000000000000A4";
const ADA: &str = "01JA00000000000000000000A5";
const BEN: &str = "01JA00000000000000000000A6";
const NED: &str = "01JA00000000000000000000A7";
const PAT: &str = "01JA00000000000000000000A8";
const TESS: &str = "01JA00000000000000000000A9";
const UMA: &str = "01JA00000000000000000000AA";
const YUKI: &str = "01JA00000000000000000000AB";
const ZOE: &str = "01JA00000000000000000000AC";
const CHAIR: &str = "01JA00000000000000000000B1";
const CHAIR_B: &str = "01JA00000000000000000000B2";
const NOTE_LANE: &str = "01JA00000000000000000000B3";
const DENTIST_TYPE: &str = "01JA00000000000000000000C1";
const HYGIENE_TYPE: &str = "01JA00000000000000000000C2";
const EXAM_TYPE: &str = "01JA00000000000000000000C3";
const ANY_TYPE: &str = "01JA00000000000000000000C4";
const HIDDEN_TYPE: &str = "01JA00000000000000000000C5";
const EMERGENCY_TYPE: &str = "01JA00000000000000000000C6";
const TESS_USER: &str = "01JA00000000000000000000D1";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const MONDAY: i64 = 1;
const TUESDAY: i64 = 2;

fn query_day() -> NaiveDate {
    date("2026-11-09")
}

struct Office {
    db: prakari::db::Db,
    patient_id: String,
}

fn ask(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key: key,
        request_hash: key,
    }
}

fn office() -> Office {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_actor(&db);
    for (id, name, role) in [
        (ANN, "Ann Brooks", Some("hygienist")),
        (BEA, "Bea Cole", Some("hygienist")),
        (CLEO, "Cleo Diaz", Some("hygienist")),
        (DEE, "Dee Ellis", Some("hygienist")),
        (ADA, "Ada Flores", Some("dentist")),
        (BEN, "Ben Grant", Some("dentist")),
        (NED, "Ned Iver", Some("dentist")),
        (PAT, "Pat Howe", None),
        (TESS, "Tess Today", Some("hygienist")),
        (UMA, "Uma Later", Some("hygienist")),
        (YUKI, "Yuki Jones", Some("hygienist")),
        (ZOE, "Zoe Ivers", Some("hygienist")),
    ] {
        insert_prakari_provider(&db, id);
        execute(
            &db,
            "UPDATE provider SET name = ?1, provider_role = ?2 WHERE id = ?3",
            rusqlite::params![name, role, id],
        );
    }
    execute(
        &db,
        "UPDATE provider SET terminated_on = '2026-11-09' WHERE id = ?1",
        [TESS],
    );
    execute(
        &db,
        "UPDATE provider SET terminated_on = '2026-11-08' WHERE id = ?1",
        [ZOE],
    );
    insert_prakari_operatory(&db, CHAIR, PRAKARI_CHICAGO_OFFICE);
    execute(
        &db,
        "UPDATE operatory SET name = 'A Chair' WHERE id = ?1",
        [CHAIR],
    );
    for (id, from, to) in [
        (ANN, "2026-01-01", None),
        (BEA, "2026-01-01", None),
        (CLEO, "2026-01-01", None),
        (DEE, "2026-01-01", None),
        (ADA, "2026-01-01", None),
        (BEN, "2026-01-01", None),
        (NED, "2026-01-01", None),
        (PAT, "2026-01-01", None),
        (TESS, "2026-01-01", None),
        (UMA, "2026-11-10", None),
        (YUKI, "2026-01-01", Some("2026-11-09")),
        (ZOE, "2026-01-01", None),
    ] {
        insert_prakari_provider_office(&db, id, PRAKARI_CHICAGO_OFFICE, from, to);
    }
    for weekday in [MONDAY, TUESDAY] {
        hours(&db, Some(ANN), None, weekday, "08:00", "17:00");
        hours(&db, None, Some(CHAIR), weekday, "08:00", "17:00");
    }
    hours(&db, Some(BEA), None, MONDAY, "08:00", "17:00");
    hours(&db, Some(CLEO), None, TUESDAY, "08:00", "17:00");
    hours(&db, Some(ADA), None, MONDAY, "08:00", "17:00");
    hours(&db, Some(ADA), None, TUESDAY, "08:00", "17:00");
    insert_type(
        &db,
        DENTIST_TYPE,
        "Crown",
        Some("dentist"),
        Some(60),
        None,
        false,
    );
    insert_type(
        &db,
        HYGIENE_TYPE,
        "Recall",
        Some("hygienist"),
        Some(60),
        None,
        false,
    );
    insert_type(
        &db,
        EXAM_TYPE,
        "Perio maintenance",
        Some("hygienist"),
        Some(60),
        Some(15),
        false,
    );
    insert_type(&db, ANY_TYPE, "Visit", None, None, None, false);
    insert_type(
        &db,
        HIDDEN_TYPE,
        "Retired recall",
        Some("hygienist"),
        Some(30),
        None,
        true,
    );
    let patient_id = make_patient(&db, "Ada");
    Office { db, patient_id }
}

fn hours(
    db: &prakari::db::Db,
    provider_id: Option<&str>,
    operatory_id: Option<&str>,
    weekday: i64,
    start_time: &str,
    end_time: &str,
) {
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id: PRAKARI_CHICAGO_OFFICE,
            provider_id,
            operatory_id,
            weekday,
            start_time,
            end_time,
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
}

fn insert_type(
    db: &prakari::db::Db,
    id: &str,
    name: &str,
    role: Option<&str>,
    default_minutes: Option<i64>,
    exam_minutes: Option<i64>,
    hidden: bool,
) {
    execute(
        db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, is_hidden, provider_role, default_minutes, exam_minutes) \
         VALUES (?1, ?2, ?3, '#336699', ?4, ?5, ?6, ?7)",
        rusqlite::params![
            id,
            PRAKARI_PRACTICE,
            name,
            i64::from(hidden),
            role,
            default_minutes,
            exam_minutes
        ],
    );
}

fn make_patient(db: &prakari::db::Db, first_name: &str) -> String {
    let person_id = patients::create_person(
        db,
        &ask(&format!("person-{first_name}")),
        &NewPerson {
            first_name,
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        db,
        &ask(&format!("patient-{first_name}")),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_CHICAGO_OFFICE,
        },
    )
    .unwrap()
}

fn local<'a>(starts: &'a str, ends: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn book_raw(
    db: &prakari::db::Db,
    key: &str,
    patient_id: &str,
    visit: LocalRange<'_>,
    chair: Option<&str>,
    dentist: Option<&str>,
    hygienist: Option<&str>,
) -> String {
    schedule::book_appointment(
        db,
        &ask(key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_CHICAGO_OFFICE,
            visit,
            operatory: chair.map(|resource_id| ResourceSegment {
                resource_id,
                range: visit,
            }),
            dentist: dentist.map(|id| ResourceSegment {
                resource_id: id,
                range: visit,
            }),
            hygienist: hygienist.map(|id| ResourceSegment {
                resource_id: id,
                range: visit,
            }),
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn typed<'a>(
    patient_id: &'a str,
    type_id: &'a str,
    starts_local: &'a str,
    minutes: i64,
    provider_id: &'a str,
    exam_dentist_id: Option<&'a str>,
) -> TypedBooking<'a> {
    TypedBooking {
        patient_id,
        office_id: PRAKARI_CHICAGO_OFFICE,
        appointment_type_id: type_id,
        starts_local,
        minutes,
        operatory_id: CHAIR,
        provider_id,
        exam_dentist_id,
        double_booking_override: None,
    }
}

fn providers_on<'a>(
    office: &'a Office,
    type_id: &'a str,
    on: NaiveDate,
) -> schedule::BookingProviders {
    providers_for(office, &office.patient_id, type_id, on)
}

fn providers_for(
    office: &Office,
    patient_id: &str,
    type_id: &str,
    on: NaiveDate,
) -> schedule::BookingProviders {
    schedule::booking_providers(
        &office.db,
        &READER,
        &BookingProviderQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            on,
            appointment_type_id: type_id,
            patient_id,
        },
    )
    .unwrap()
}

fn see(
    office: &Office,
    patient_id: &str,
    key: &str,
    day: &str,
    hygienist: Option<&str>,
    dentist: Option<&str>,
) {
    let starts = format!("{day}T09:00:00");
    let ends = format!("{day}T10:00:00");
    book_raw(
        &office.db,
        key,
        patient_id,
        local(&starts, &ends),
        Some(CHAIR),
        dentist,
        hygienist,
    );
}

fn openings<'a>(
    office: &'a Office,
    patient_id: &'a str,
    type_id: &'a str,
    minutes: i64,
    provider: ProviderChoice<'a>,
    exam_dentist: ExamDentistChoice<'a>,
) -> schedule::BookingOpenings {
    schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: type_id,
            patient_id,
            minutes,
            from: query_day(),
            through: query_day(),
            provider,
            exam_dentist,
            except_appointment_id: None,
        },
    )
    .unwrap()
}

fn ids_of(providers: &[schedule::NamedProvider]) -> Vec<&str> {
    providers
        .iter()
        .map(|provider| provider.id.as_str())
        .collect()
}

fn held(db: &prakari::db::Db, appointment_id: &str, role: &str) -> (String, String, String) {
    db.conn()
        .query_row(
            "SELECT COALESCE(operatory_id, provider_id, ''), starts_at, ends_at \
             FROM resource_reservation \
             WHERE appointment_id = ?1 AND role = ?2 AND released_at IS NULL",
            [appointment_id, role],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

fn role_count(db: &prakari::db::Db, appointment_id: &str, role: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM resource_reservation \
             WHERE appointment_id = ?1 AND role = ?2 AND released_at IS NULL",
            [appointment_id, role],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn qualifying_providers_follow_role_office_membership_and_termination() {
    let office = office();
    let hygienists = providers_on(&office, HYGIENE_TYPE, query_day());
    assert_eq!(
        ids_of(&hygienists.providers),
        vec![ANN, BEA, CLEO, DEE, TESS]
    );
    assert!(hygienists.dentists.is_empty());
    assert_eq!(hygienists.default_dentist_id, None);
    let dentists = providers_on(&office, DENTIST_TYPE, query_day());
    assert_eq!(ids_of(&dentists.providers), vec![ADA, BEN, NED]);
    let next_day = date("2026-11-10");
    let after_tess = providers_on(&office, HYGIENE_TYPE, next_day);
    assert_eq!(
        ids_of(&after_tess.providers),
        vec![ANN, BEA, CLEO, DEE, UMA]
    );
}

#[test]
fn a_hygienist_type_lists_a_provider_once_their_role_is_set() {
    let office = office();
    let before = providers_on(&office, HYGIENE_TYPE, query_day());
    assert!(!ids_of(&before.providers).contains(&PAT));
    organization::set_provider_role(
        &office.db,
        &ask("set-pat-hygienist"),
        PAT,
        Some(ProviderRole::Hygienist),
    )
    .unwrap();
    let after = providers_on(&office, HYGIENE_TYPE, query_day());
    assert!(ids_of(&after.providers).contains(&PAT));
}

#[test]
fn a_null_provider_role_lists_every_active_provider() {
    let office = office();
    let everyone = providers_on(&office, ANY_TYPE, query_day());
    assert_eq!(
        ids_of(&everyone.providers),
        vec![ADA, ANN, BEA, BEN, CLEO, DEE, NED, PAT, TESS]
    );
    assert!(everyone.dentists.is_empty());
}

#[test]
fn hidden_appointment_types_are_omitted_from_the_booking_list() {
    let office = office();
    let listed = schedule::appointment_types(&office.db, &READER, PRAKARI_CHICAGO_OFFICE).unwrap();
    let ids: Vec<&str> = listed.iter().map(|kind| kind.id.as_str()).collect();
    assert_eq!(ids, vec![DENTIST_TYPE, EXAM_TYPE, HYGIENE_TYPE, ANY_TYPE]);
    let exam = listed.iter().find(|kind| kind.id == EXAM_TYPE).unwrap();
    assert_eq!(exam.provider_role.as_deref(), Some("hygienist"));
    assert_eq!(exam.default_minutes, Some(60));
    assert_eq!(exam.exam_minutes, Some(15));
    assert!(exam.color == "#336699");
}

#[test]
fn last_seen_provider_skips_cancelled_no_show_and_future_visits() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    hours(&office.db, Some(BEN), None, MONDAY, "08:00", "17:00");
    book_raw(
        &office.db,
        "ann-kept",
        &office.patient_id,
        local("2026-06-15T08:00:00", "2026-06-15T09:00:00"),
        Some(CHAIR),
        None,
        Some(ANN),
    );
    let cancelled = book_raw(
        &office.db,
        "bea-cancelled",
        &office.patient_id,
        local("2026-06-15T11:00:00", "2026-06-15T12:00:00"),
        Some(CHAIR),
        None,
        Some(BEA),
    );
    schedule::cancel_appointment(&office.db, &ask("cancel-bea"), &cancelled).unwrap();
    let missed = book_raw(
        &office.db,
        "cleo-missed",
        &office.patient_id,
        local("2026-11-03T09:00:00", "2026-11-03T10:00:00"),
        Some(CHAIR),
        None,
        Some(CLEO),
    );
    schedule::mark_no_show(&office.db, &ask("miss-cleo"), &missed).unwrap();
    book_raw(
        &office.db,
        "dee-later",
        &office.patient_id,
        local("2026-11-09T09:00:00", "2026-11-09T10:00:00"),
        Some(CHAIR),
        None,
        Some(DEE),
    );
    book_raw(
        &office.db,
        "ada-kept",
        &office.patient_id,
        local("2026-06-15T13:00:00", "2026-06-15T14:00:00"),
        Some(CHAIR),
        Some(ADA),
        None,
    );
    let cancelled_dentist = book_raw(
        &office.db,
        "ben-cancelled",
        &office.patient_id,
        local("2026-06-15T15:00:00", "2026-06-15T16:00:00"),
        Some(CHAIR),
        Some(BEN),
        None,
    );
    schedule::cancel_appointment(&office.db, &ask("cancel-ben"), &cancelled_dentist).unwrap();
    let listed = providers_on(&office, EXAM_TYPE, query_day());
    assert_eq!(listed.default_provider_id.as_deref(), Some(ANN));
    assert_eq!(listed.default_dentist_id.as_deref(), Some(ADA));
}

#[test]
fn last_seen_provider_is_null_when_that_provider_no_longer_qualifies() {
    let office = office();
    hours(&office.db, Some(ZOE), None, MONDAY, "08:00", "17:00");
    book_raw(
        &office.db,
        "ann-earlier",
        &office.patient_id,
        local("2026-06-15T08:00:00", "2026-06-15T09:00:00"),
        Some(CHAIR),
        None,
        Some(ANN),
    );
    book_raw(
        &office.db,
        "zoe-latest",
        &office.patient_id,
        local("2026-11-02T09:00:00", "2026-11-02T10:00:00"),
        Some(CHAIR),
        None,
        Some(ZOE),
    );
    let listed = providers_on(&office, HYGIENE_TYPE, query_day());
    assert_eq!(listed.default_provider_id, None);
    assert!(ids_of(&listed.providers).contains(&ANN));
    assert!(!ids_of(&listed.providers).contains(&ZOE));
}

#[test]
fn four_visits_with_one_hygienist_keep_her_the_default_after_one_later_visit_with_another() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    for (key, day) in [
        ("ann-1", "2026-06-01"),
        ("ann-2", "2026-06-08"),
        ("ann-3", "2026-06-15"),
        ("ann-4", "2026-06-22"),
    ] {
        see(&office, &office.patient_id, key, day, Some(ANN), None);
    }
    see(
        &office,
        &office.patient_id,
        "dee-later",
        "2026-06-29",
        Some(DEE),
        None,
    );
    let listed = providers_on(&office, HYGIENE_TYPE, query_day());
    assert_eq!(listed.default_provider_id.as_deref(), Some(ANN));
    let provider = listed.default_provider_id.unwrap();
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("book-usual"),
        &typed(
            &office.patient_id,
            HYGIENE_TYPE,
            "2026-11-09T08:00:00",
            60,
            &provider,
            None,
        ),
    )
    .unwrap();
    assert_eq!(held(&office.db, &booked.appointment_id, "hygienist").0, ANN);
}

#[test]
fn three_of_the_last_four_visits_with_a_new_hygienist_make_her_the_default() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    for (key, day) in [
        ("ann-1", "2026-06-01"),
        ("ann-2", "2026-06-08"),
        ("ann-3", "2026-06-15"),
        ("ann-4", "2026-06-22"),
    ] {
        see(&office, &office.patient_id, key, day, Some(ANN), None);
    }
    for (key, day) in [
        ("dee-1", "2026-06-29"),
        ("dee-2", "2026-07-06"),
        ("dee-3", "2026-07-13"),
    ] {
        see(&office, &office.patient_id, key, day, Some(DEE), None);
    }
    let listed = providers_on(&office, HYGIENE_TYPE, query_day());
    assert_eq!(listed.default_provider_id.as_deref(), Some(DEE));
}

#[test]
fn two_each_in_the_last_four_visits_default_to_the_one_seen_most_recently() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    for (key, day, hygienist) in [
        ("recent-1", "2026-06-01", ANN),
        ("recent-2", "2026-06-08", DEE),
        ("recent-3", "2026-06-15", ANN),
        ("recent-4", "2026-06-22", DEE),
    ] {
        see(&office, &office.patient_id, key, day, Some(hygienist), None);
    }
    assert_eq!(
        providers_on(&office, HYGIENE_TYPE, query_day())
            .default_provider_id
            .as_deref(),
        Some(DEE)
    );
    let mirrored = make_patient(&office.db, "Mirrored");
    for (key, day, hygienist) in [
        ("mirror-1", "2026-06-01", DEE),
        ("mirror-2", "2026-06-08", ANN),
        ("mirror-3", "2026-06-15", DEE),
        ("mirror-4", "2026-06-22", ANN),
    ] {
        let starts = format!("{day}T11:00:00");
        let ends = format!("{day}T12:00:00");
        book_raw(
            &office.db,
            key,
            &mirrored,
            local(&starts, &ends),
            Some(CHAIR),
            None,
            Some(hygienist),
        );
    }
    assert_eq!(
        providers_for(&office, &mirrored, HYGIENE_TYPE, query_day())
            .default_provider_id
            .as_deref(),
        Some(ANN)
    );
    let clustered = make_patient(&office.db, "Clustered");
    for (key, day, hygienist) in [
        ("cluster-1", "2026-06-01", ANN),
        ("cluster-2", "2026-06-08", DEE),
        ("cluster-3", "2026-06-15", DEE),
        ("cluster-4", "2026-06-22", ANN),
    ] {
        let starts = format!("{day}T13:00:00");
        let ends = format!("{day}T14:00:00");
        book_raw(
            &office.db,
            key,
            &clustered,
            local(&starts, &ends),
            Some(CHAIR),
            None,
            Some(hygienist),
        );
    }
    assert_eq!(
        providers_for(&office, &clustered, HYGIENE_TYPE, query_day())
            .default_provider_id
            .as_deref(),
        Some(ANN)
    );
    let reversed = make_patient(&office.db, "Reversed");
    for (key, day, hygienist) in [
        ("reversed-1", "2026-06-01", DEE),
        ("reversed-2", "2026-06-08", ANN),
        ("reversed-3", "2026-06-15", ANN),
        ("reversed-4", "2026-06-22", DEE),
    ] {
        let starts = format!("{day}T15:00:00");
        let ends = format!("{day}T16:00:00");
        book_raw(
            &office.db,
            key,
            &reversed,
            local(&starts, &ends),
            Some(CHAIR),
            None,
            Some(hygienist),
        );
    }
    assert_eq!(
        providers_for(&office, &reversed, HYGIENE_TYPE, query_day())
            .default_provider_id
            .as_deref(),
        Some(DEE)
    );
}

#[test]
fn a_future_visit_with_another_hygienist_does_not_change_the_default() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    for (key, day) in [
        ("ann-1", "2026-06-01"),
        ("ann-2", "2026-06-08"),
        ("ann-3", "2026-06-15"),
        ("ann-4", "2026-06-22"),
    ] {
        see(&office, &office.patient_id, key, day, Some(ANN), None);
    }
    see(
        &office,
        &office.patient_id,
        "dee-future",
        "2026-11-09",
        Some(DEE),
        None,
    );
    let listed = providers_on(&office, HYGIENE_TYPE, query_day());
    assert_eq!(listed.default_provider_id.as_deref(), Some(ANN));
}

#[test]
fn preferred_openings_follow_the_hygienist_seen_most_in_the_last_four_visits() {
    let office = office();
    hours(&office.db, Some(DEE), None, MONDAY, "08:00", "17:00");
    for (key, day) in [
        ("ann-1", "2026-06-01"),
        ("ann-2", "2026-06-08"),
        ("ann-3", "2026-06-15"),
        ("ann-4", "2026-06-22"),
    ] {
        see(&office, &office.patient_id, key, day, Some(ANN), None);
    }
    see(
        &office,
        &office.patient_id,
        "dee-later",
        "2026-06-29",
        Some(DEE),
        None,
    );
    let preferred = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Preferred,
        ExamDentistChoice::None,
    );
    assert!(!preferred.slots.is_empty());
    assert!(preferred.slots.iter().all(|slot| slot.provider_id == ANN));
}

#[test]
fn four_dentist_visits_keep_that_dentist_the_exam_default_after_one_later_visit_with_another() {
    let office = office();
    hours(&office.db, Some(BEN), None, MONDAY, "08:00", "17:00");
    for (key, day) in [
        ("ada-1", "2026-06-01"),
        ("ada-2", "2026-06-08"),
        ("ada-3", "2026-06-15"),
        ("ada-4", "2026-06-22"),
    ] {
        see(&office, &office.patient_id, key, day, None, Some(ADA));
    }
    see(
        &office,
        &office.patient_id,
        "ben-later",
        "2026-06-29",
        None,
        Some(BEN),
    );
    let listed = providers_on(&office, EXAM_TYPE, query_day());
    assert_eq!(listed.default_dentist_id.as_deref(), Some(ADA));
    assert_eq!(listed.default_provider_id, None);
}

#[test]
fn booking_providers_forbidden_for_an_unknown_patient_answers_like_a_known_one() {
    let office = office();
    insert_user_with_template(&office.db, TESS_USER, "Technical Support", "it");
    let reader = prakari::commands::Reader { user_id: TESS_USER };
    for patient_id in [office.patient_id.as_str(), MISSING_ID] {
        let outcome = schedule::booking_providers(
            &office.db,
            &reader,
            &BookingProviderQuery {
                office_id: PRAKARI_CHICAGO_OFFICE,
                on: NaiveDate::from_ymd_opt(2026, 11, 2).unwrap(),
                appointment_type_id: ANY_TYPE,
                patient_id,
            },
        );
        assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    }
    let denied: i64 = office
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'booking_providers' AND outcome = 'denied'",
            [TESS_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied, 2);
}

#[test]
fn looking_up_booking_providers_audits_the_patient() {
    let office = office();
    providers_on(&office, HYGIENE_TYPE, query_day());
    let rows: Vec<(String, String, String, Option<String>, String)> = office
        .db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome FROM audit_event \
             WHERE user_id = ?1 AND command_id IS NULL ORDER BY position",
        )
        .unwrap()
        .query_map([PRAKARI_ACTOR], |row| {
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
        rows,
        vec![(
            "booking_providers".to_string(),
            "patient".to_string(),
            office.patient_id.clone(),
            Some(office.patient_id.clone()),
            "success".to_string(),
        )]
    );
}

#[test]
fn booking_a_dentist_type_reserves_the_dentist_and_chair_for_the_whole_visit() {
    let office = office();
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("dentist-visit"),
        &typed(
            &office.patient_id,
            DENTIST_TYPE,
            "2026-06-15T09:00:00",
            60,
            ADA,
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        held(&office.db, &booked.appointment_id, "dentist"),
        (
            ADA.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(
        held(&office.db, &booked.appointment_id, "operatory"),
        (
            CHAIR.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(
        role_count(&office.db, &booked.appointment_id, "hygienist"),
        0
    );
    assert_eq!(booked.event_id.len(), 26);
}

#[test]
fn a_provider_with_no_role_books_a_type_with_no_role_as_the_dentist() {
    let office = office();
    hours(&office.db, Some(PAT), None, MONDAY, "08:00", "17:00");
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("unroled-visit"),
        &typed(
            &office.patient_id,
            ANY_TYPE,
            "2026-06-15T09:00:00",
            60,
            PAT,
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        held(&office.db, &booked.appointment_id, "dentist").0,
        PAT.to_string()
    );
    assert_eq!(
        role_count(&office.db, &booked.appointment_id, "hygienist"),
        0
    );
}

#[test]
fn booking_a_hygienist_type_reserves_the_hygienist_and_chair_for_the_whole_visit() {
    let office = office();
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("hygiene-visit"),
        &typed(
            &office.patient_id,
            HYGIENE_TYPE,
            "2026-06-15T09:00:00",
            60,
            ANN,
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        held(&office.db, &booked.appointment_id, "hygienist"),
        (
            ANN.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(
        held(&office.db, &booked.appointment_id, "operatory"),
        (
            CHAIR.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(role_count(&office.db, &booked.appointment_id, "dentist"), 0);
}

#[test]
fn booking_a_hygiene_exam_reserves_the_dentist_for_the_last_exam_minutes() {
    let office = office();
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("exam-visit"),
        &typed(
            &office.patient_id,
            EXAM_TYPE,
            "2026-06-15T09:00:00",
            60,
            ANN,
            Some(ADA),
        ),
    )
    .unwrap();
    assert_eq!(
        held(&office.db, &booked.appointment_id, "hygienist"),
        (
            ANN.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(
        held(&office.db, &booked.appointment_id, "operatory"),
        (
            CHAIR.to_string(),
            "2026-06-15T14:00:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
    assert_eq!(
        held(&office.db, &booked.appointment_id, "dentist"),
        (
            ADA.to_string(),
            "2026-06-15T14:45:00.000Z".to_string(),
            "2026-06-15T15:00:00.000Z".to_string()
        )
    );
}

#[test]
fn replaying_a_typed_booking_key_returns_the_stored_appointment() {
    let office = office();
    let booking = typed(
        &office.patient_id,
        HYGIENE_TYPE,
        "2026-06-15T09:00:00",
        60,
        ANN,
        None,
    );
    let first = schedule::book_typed_appointment(&office.db, &ask("same-key"), &booking).unwrap();
    let second = schedule::book_typed_appointment(&office.db, &ask("same-key"), &booking).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        office
            .db
            .conn()
            .query_row("SELECT COUNT(*) FROM appointment", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let changed = CommandRequest {
        request_hash: "other-body",
        ..ask("same-key")
    };
    let refused = schedule::book_typed_appointment(&office.db, &changed, &booking);
    assert!(matches!(
        refused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
}

#[test]
fn preferred_openings_are_only_the_last_seen_providers_slots() {
    let office = office();
    book_raw(
        &office.db,
        "saw-ann",
        &office.patient_id,
        local("2026-06-15T08:00:00", "2026-06-15T09:00:00"),
        Some(CHAIR),
        None,
        Some(ANN),
    );
    let preferred = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Preferred,
        ExamDentistChoice::None,
    );
    assert!(preferred.slots.iter().all(|slot| slot.provider_id == ANN));
    assert_eq!(preferred.slots[0].starts_local, "2026-11-09T08:00:00");
    let first = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::FirstAvailable,
        ExamDentistChoice::None,
    );
    assert_eq!(first.slots[0].starts_local, "2026-11-09T08:00:00");
    assert_eq!(first.slots[0].provider_id, ANN);
    assert_eq!(first.slots[1].starts_local, "2026-11-09T08:00:00");
    assert_eq!(first.slots[1].provider_id, BEA);
    let providers: BTreeSet<&str> = first
        .slots
        .iter()
        .map(|slot| slot.provider_id.as_str())
        .collect();
    assert_eq!(providers, BTreeSet::from([ANN, BEA]));
}

#[test]
fn preferred_openings_with_no_history_match_first_available() {
    let office = office();
    let stranger = make_patient(&office.db, "Grace");
    let preferred = openings(
        &office,
        &stranger,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Preferred,
        ExamDentistChoice::None,
    );
    let first = openings(
        &office,
        &stranger,
        HYGIENE_TYPE,
        60,
        ProviderChoice::FirstAvailable,
        ExamDentistChoice::None,
    );
    assert_eq!(preferred, first);
    assert!(preferred.slots.iter().any(|slot| slot.provider_id == ANN));
    assert!(preferred.slots.iter().any(|slot| slot.provider_id == BEA));
}

#[test]
fn a_slot_with_no_free_chair_is_excluded() {
    let office = office();
    execute(
        &office.db,
        "DELETE FROM availability_rule WHERE operatory_id = ?1",
        [CHAIR],
    );
    hours(&office.db, None, Some(CHAIR), MONDAY, "08:00", "09:00");
    let slots = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::None,
    );
    assert!(!slots.truncated);
    assert_eq!(
        slots
            .slots
            .iter()
            .map(|slot| slot.starts_local.as_str())
            .collect::<Vec<_>>(),
        vec!["2026-11-09T08:00:00"]
    );
    assert_eq!(slots.slots[0].operatory_id, CHAIR);
}

#[test]
fn a_hygiene_slot_without_a_free_dentist_for_the_exam_tail_is_excluded() {
    let office = office();
    let blocker = make_patient(&office.db, "Blocker");
    book_raw(
        &office.db,
        "ada-busy",
        &blocker,
        local("2026-11-09T08:00:00", "2026-11-09T17:00:00"),
        None,
        Some(ADA),
        None,
    );
    let blocked = openings(
        &office,
        &office.patient_id,
        EXAM_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::FirstAvailable,
    );
    assert!(blocked.slots.is_empty());
    hours(&office.db, Some(NED), None, MONDAY, "08:45", "10:00");
    let tail = openings(
        &office,
        &office.patient_id,
        EXAM_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::Dentist(NED),
    );
    let starts: Vec<&str> = tail
        .slots
        .iter()
        .map(|slot| slot.starts_local.as_str())
        .collect();
    assert!(starts.contains(&"2026-11-09T08:00:00"));
    assert!(!starts.contains(&"2026-11-09T09:15:00"));
    assert!(
        tail.slots
            .iter()
            .all(|slot| slot.exam_dentist_id.as_deref() == Some(NED))
    );
    let skipped = openings(
        &office,
        &office.patient_id,
        EXAM_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::None,
    );
    assert!(
        skipped
            .slots
            .iter()
            .any(|slot| slot.starts_local == "2026-11-09T09:15:00")
    );
    assert!(
        skipped
            .slots
            .iter()
            .all(|slot| slot.exam_dentist_id.is_none())
    );
}

#[test]
fn in_zone_openings_sort_ahead_of_earlier_openings() {
    let office = office();
    execute(
        &office.db,
        "INSERT INTO schedule_zone \
         (office_id, provider_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, ?4, '10:00', '12:00', '2026-01-01')",
        rusqlite::params![PRAKARI_CHICAGO_OFFICE, ANN, HYGIENE_TYPE, MONDAY],
    );
    let slots = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::None,
    );
    assert_eq!(slots.slots[0].starts_local, "2026-11-09T10:00:00");
    assert!(slots.slots[0].in_matching_zone);
    let early = slots
        .slots
        .iter()
        .find(|slot| slot.starts_local == "2026-11-09T08:00:00")
        .unwrap();
    assert!(!early.in_matching_zone);
    let in_zone = slots
        .slots
        .iter()
        .position(|slot| slot.starts_local == "2026-11-09T10:00:00")
        .unwrap();
    let out_of_zone = slots
        .slots
        .iter()
        .position(|slot| slot.starts_local == "2026-11-09T08:00:00")
        .unwrap();
    assert!(in_zone < out_of_zone);
}

#[test]
fn the_first_free_chair_in_name_order_is_chosen() {
    let office = office();
    execute(
        &office.db,
        "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, '0 Note', 'note_lane')",
        [NOTE_LANE, PRAKARI_CHICAGO_OFFICE],
    );
    hours(&office.db, None, Some(NOTE_LANE), MONDAY, "08:00", "17:00");
    insert_prakari_operatory(&office.db, CHAIR_B, PRAKARI_CHICAGO_OFFICE);
    execute(
        &office.db,
        "UPDATE operatory SET name = 'B Chair' WHERE id = ?1",
        [CHAIR_B],
    );
    hours(&office.db, None, Some(CHAIR_B), MONDAY, "08:00", "17:00");
    let slots = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        60,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::None,
    );
    assert_eq!(slots.slots[0].operatory_id, CHAIR);
    assert!(slots.slots.iter().all(|slot| slot.operatory_id == CHAIR));
}

#[test]
fn booking_openings_cap_at_fifty_and_mark_truncated() {
    let office = office();
    let slots = openings(
        &office,
        &office.patient_id,
        HYGIENE_TYPE,
        30,
        ProviderChoice::Provider(ANN),
        ExamDentistChoice::None,
    );
    assert_eq!(slots.slots.len(), 50);
    assert!(slots.truncated);
    assert_eq!(slots.slots[0].starts_local, "2026-11-09T08:00:00");
}

#[test]
fn a_typed_booking_refuses_an_exam_the_type_does_not_offer() {
    let office = office();
    let refused = schedule::book_typed_appointment(
        &office.db,
        &ask("no-exam"),
        &typed(
            &office.patient_id,
            HYGIENE_TYPE,
            "2026-06-15T09:00:00",
            60,
            ANN,
            Some(ADA),
        ),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Booking(BookingError::ExamNotOffered))
    ));
    assert_eq!(
        office
            .db
            .conn()
            .query_row("SELECT COUNT(*) FROM appointment", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

fn move_to(starts_local: &str, minutes: i64) -> schedule::TypedMove<'_> {
    schedule::TypedMove {
        starts_local,
        minutes,
        operatory_id: CHAIR,
        provider_id: ADA,
        exam_dentist_id: None,
        double_booking_override: None,
    }
}

fn book_dentist_visit(office: &Office, key: &str, patient_id: &str, starts_local: &str) -> String {
    schedule::book_typed_appointment(
        &office.db,
        &ask(key),
        &typed(patient_id, DENTIST_TYPE, starts_local, 60, ADA, None),
    )
    .unwrap()
    .appointment_id
}

fn reservation_rows(office: &Office) -> Vec<(String, String, Option<String>)> {
    office
        .db
        .conn()
        .prepare(
            "SELECT appointment_id, starts_at, released_at FROM resource_reservation ORDER BY id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn event_count(office: &Office) -> i64 {
    office
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM appointment_event", [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn a_move_check_allows_a_slot_overlapping_the_visits_own_old_time_and_writes_nothing() {
    let office = office();
    let appointment_id =
        book_dentist_visit(&office, "visit", &office.patient_id, "2026-06-15T09:00:00");
    let before = reservation_rows(&office);
    let events_before = event_count(&office);
    let checked = schedule::check_move(
        &office.db,
        &READER,
        &appointment_id,
        &move_to("2026-06-15T09:30:00", 60),
    );
    assert!(checked.is_ok(), "{checked:?}");
    assert_eq!(reservation_rows(&office), before);
    let stored: String = office
        .db
        .conn()
        .query_row(
            "SELECT starts_local FROM appointment WHERE id = ?1",
            [&appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, "2026-06-15T09:00:00");
    assert_eq!(event_count(&office), events_before);
}

fn insert_chair_blockout(office: &Office) {
    execute(
        &office.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-06-15T00:00:00.000Z')",
        [MISSING_ID, PRAKARI_ACTOR],
    );
    execute(
        &office.db,
        "INSERT INTO resource_reservation \
         (office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'operatory', ?2, '2026-06-15T15:00:00.000Z', \
                 '2026-06-15T16:00:00.000Z', ?3)",
        [PRAKARI_CHICAGO_OFFICE, CHAIR, MISSING_ID],
    );
}

#[test]
fn a_move_check_refuses_a_slot_overlapping_a_blockout_without_an_appointment() {
    let office = office();
    let mover = book_dentist_visit(&office, "mover", &office.patient_id, "2026-06-15T09:00:00");
    insert_chair_blockout(&office);
    let checked = schedule::check_move(
        &office.db,
        &READER,
        &mover,
        &move_to("2026-06-15T09:30:00", 60),
    );
    assert!(
        matches!(
            checked,
            Err(CommandError::Booking(
                BookingError::ResourceAlreadyReserved {
                    role: schedule::ReservationRole::Operatory,
                    overridable: false,
                    ..
                }
            ))
        ),
        "{checked:?}"
    );
}

#[test]
fn booking_refuses_a_slot_overlapping_a_blockout_without_an_appointment() {
    let office = office();
    insert_chair_blockout(&office);
    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("blocked-booking"),
        &typed(
            &office.patient_id,
            DENTIST_TYPE,
            "2026-06-15T09:30:00",
            60,
            ADA,
            None,
        ),
    );
    assert!(
        matches!(
            booked,
            Err(CommandError::Booking(
                BookingError::ResourceAlreadyReserved {
                    role: schedule::ReservationRole::Operatory,
                    overridable: false,
                    ..
                }
            ))
        ),
        "{booked:?}"
    );
}

#[test]
fn a_move_check_refuses_a_slot_another_visit_holds() {
    let office = office();
    let other = make_patient(&office.db, "Other");
    let mover = book_dentist_visit(&office, "mover", &office.patient_id, "2026-06-15T09:00:00");
    book_dentist_visit(&office, "holder", &other, "2026-06-15T10:00:00");
    let checked = schedule::check_move(
        &office.db,
        &READER,
        &mover,
        &move_to("2026-06-15T09:30:00", 60),
    );
    assert!(
        matches!(
            checked,
            Err(CommandError::Booking(
                BookingError::ResourceAlreadyReserved {
                    role: schedule::ReservationRole::Operatory,
                    overridable: false,
                    ..
                }
            ))
        ),
        "{checked:?}"
    );
}

#[test]
fn a_move_check_refuses_a_cancelled_visit() {
    let office = office();
    let appointment_id =
        book_dentist_visit(&office, "visit", &office.patient_id, "2026-06-15T09:00:00");
    schedule::cancel_appointment(&office.db, &ask("cancel"), &appointment_id).unwrap();
    let checked = schedule::check_move(
        &office.db,
        &READER,
        &appointment_id,
        &move_to("2026-06-15T11:00:00", 60),
    );
    assert!(
        matches!(
            checked,
            Err(CommandError::Booking(BookingError::AppointmentNotScheduled))
        ),
        "{checked:?}"
    );
}

#[test]
fn a_move_check_of_an_unknown_visit_is_refused() {
    let office = office();
    let checked = schedule::check_move(
        &office.db,
        &READER,
        MISSING_ID,
        &move_to("2026-06-15T11:00:00", 60),
    );
    assert!(
        matches!(
            checked,
            Err(CommandError::Booking(BookingError::UnknownAppointment))
        ),
        "{checked:?}"
    );
}

fn with_second_chair(office: &Office) {
    insert_prakari_operatory(&office.db, CHAIR_B, PRAKARI_CHICAGO_OFFICE);
    execute(
        &office.db,
        "UPDATE operatory SET name = 'B Chair' WHERE id = ?1",
        [CHAIR_B],
    );
    hours(&office.db, None, Some(CHAIR_B), MONDAY, "08:00", "17:00");
}

fn book_recall(
    office: &Office,
    key: &str,
    patient_id: &str,
    chair: &str,
    provider: &str,
    starts_local: &str,
) -> String {
    schedule::book_typed_appointment(
        &office.db,
        &ask(key),
        &TypedBooking {
            operatory_id: chair,
            ..typed(patient_id, HYGIENE_TYPE, starts_local, 60, provider, None)
        },
    )
    .unwrap()
    .appointment_id
}

fn recall_starts(office: &Office, patient_id: &str, except: Option<&str>) -> Vec<String> {
    recall_starts_on(office, patient_id, except, query_day())
}

fn recall_starts_on(
    office: &Office,
    patient_id: &str,
    except: Option<&str>,
    day: NaiveDate,
) -> Vec<String> {
    schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: HYGIENE_TYPE,
            patient_id,
            minutes: 60,
            from: day,
            through: day,
            provider: ProviderChoice::Provider(ANN),
            exam_dentist: ExamDentistChoice::None,
            except_appointment_id: except,
        },
    )
    .unwrap()
    .slots
    .into_iter()
    .map(|slot| slot.starts_local)
    .collect()
}

#[test]
fn openings_skip_every_start_overlapping_the_patients_own_visit_in_another_chair() {
    let office = office();
    with_second_chair(&office);
    book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T08:00:00",
    );
    let own = recall_starts(&office, &office.patient_id, None);
    assert_eq!(own.first().map(String::as_str), Some("2026-11-09T09:00:00"));
    let other = make_patient(&office.db, "Other");
    let theirs = recall_starts(&office, &other, None);
    assert_eq!(
        theirs.first().map(String::as_str),
        Some("2026-11-09T08:00:00")
    );
}

#[test]
fn openings_for_a_reschedule_may_overlap_the_visit_being_moved() {
    let office = office();
    with_second_chair(&office);
    let moving = book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T08:00:00",
    );
    let moved = recall_starts(&office, &office.patient_id, Some(&moving));
    assert_eq!(
        moved.first().map(String::as_str),
        Some("2026-11-09T08:00:00")
    );
}

#[test]
fn a_reschedule_still_skips_the_patients_other_visits() {
    let office = office();
    with_second_chair(&office);
    let moving = book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T08:00:00",
    );
    book_recall(
        &office,
        "later",
        &office.patient_id,
        CHAIR_B,
        BEA,
        "2026-11-09T13:00:00",
    );
    let moved = recall_starts(&office, &office.patient_id, Some(&moving));
    assert!(moved.contains(&"2026-11-09T08:00:00".to_string()));
    assert!(!moved.contains(&"2026-11-09T12:30:00".to_string()));
    assert!(!moved.contains(&"2026-11-09T13:00:00".to_string()));
    assert!(moved.contains(&"2026-11-09T14:00:00".to_string()));
}

#[test]
fn a_cancelled_visit_no_longer_blocks_the_patients_openings() {
    let office = office();
    with_second_chair(&office);
    let visit = book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T08:00:00",
    );
    schedule::cancel_appointment(&office.db, &ask("cancel-own"), &visit).unwrap();
    let starts = recall_starts(&office, &office.patient_id, None);
    assert_eq!(
        starts.first().map(String::as_str),
        Some("2026-11-09T08:00:00")
    );
}

#[test]
fn a_no_show_visit_no_longer_blocks_the_patients_openings() {
    let office = office();
    let visit = book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        ANN,
        "2026-11-03T08:30:00",
    );
    schedule::mark_no_show(&office.db, &ask("miss-own"), &visit).unwrap();
    let starts = recall_starts_on(&office, &office.patient_id, None, date("2026-11-03"));
    assert_eq!(
        starts.first().map(String::as_str),
        Some("2026-11-03T08:00:00")
    );
}

#[test]
fn the_old_time_of_a_rescheduled_visit_no_longer_blocks_the_patients_openings() {
    let office = office();
    with_second_chair(&office);
    let visit = book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T08:00:00",
    );
    schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-own"),
        &visit,
        &schedule::TypedMove {
            starts_local: "2026-11-09T13:00:00",
            minutes: 60,
            operatory_id: CHAIR,
            provider_id: BEA,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    let starts = recall_starts(&office, &office.patient_id, None);
    assert_eq!(
        starts.first().map(String::as_str),
        Some("2026-11-09T08:00:00")
    );
    assert!(!starts.contains(&"2026-11-09T13:00:00".to_string()));
    assert!(starts.contains(&"2026-11-09T12:00:00".to_string()));
}

#[test]
fn a_slot_ending_exactly_when_the_patients_visit_starts_is_offered() {
    let office = office();
    with_second_chair(&office);
    book_recall(
        &office,
        "own",
        &office.patient_id,
        CHAIR,
        BEA,
        "2026-11-09T10:00:00",
    );
    let starts = recall_starts(&office, &office.patient_id, None);
    assert!(starts.contains(&"2026-11-09T09:00:00".to_string()));
    assert!(!starts.contains(&"2026-11-09T09:05:00".to_string()));
    assert!(!starts.contains(&"2026-11-09T10:55:00".to_string()));
    assert!(starts.contains(&"2026-11-09T11:00:00".to_string()));
}

fn reschedule_slots(office: &Office, moving: Option<&str>) -> Vec<(String, String, String)> {
    schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: HYGIENE_TYPE,
            patient_id: &office.patient_id,
            minutes: 60,
            from: query_day(),
            through: query_day(),
            provider: ProviderChoice::Provider(ANN),
            exam_dentist: ExamDentistChoice::None,
            except_appointment_id: moving,
        },
    )
    .unwrap()
    .slots
    .into_iter()
    .map(|slot| (slot.starts_local, slot.operatory_id, slot.provider_id))
    .collect()
}

fn overlap_slot() -> (String, String, String) {
    (
        "2026-11-09T09:30:00".to_string(),
        CHAIR.to_string(),
        ANN.to_string(),
    )
}

fn moving_recall(office: &Office) -> String {
    book_recall(
        office,
        "moving",
        &office.patient_id,
        CHAIR,
        ANN,
        "2026-11-09T09:00:00",
    )
}

#[test]
fn reschedule_openings_exclude_the_named_visits_chair_and_provider_reservations() {
    let office = office();
    let moving = moving_recall(&office);
    let slots = reschedule_slots(&office, Some(&moving));
    assert_eq!(
        slots.iter().find(|slot| **slot == overlap_slot()),
        Some(&overlap_slot())
    );
    let moved = schedule::reschedule_typed_appointment(
        &office.db,
        &ask("overlapping-move"),
        &moving,
        &schedule::TypedMove {
            starts_local: "2026-11-09T09:30:00",
            minutes: 60,
            operatory_id: CHAIR,
            provider_id: ANN,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_eq!(moved.appointment_id, moving);
}

#[test]
fn openings_without_an_appointment_id_keep_the_current_time_busy() {
    let office = office();
    let moving = moving_recall(&office);
    assert_eq!(
        reschedule_slots(&office, None)
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        0
    );
    assert_eq!(
        reschedule_slots(&office, Some(&moving))
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        1
    );
}

fn assert_other_reservation_blocks(chair: &str, provider: &str) {
    let office = office();
    with_second_chair(&office);
    let moving = moving_recall(&office);
    let other = make_patient(&office.db, "Other");
    let holder = book_recall(
        &office,
        "other",
        &other,
        chair,
        provider,
        "2026-11-09T10:00:00",
    );
    let blocked = reschedule_slots(&office, Some(&moving));
    assert_eq!(
        blocked
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        0
    );
    schedule::cancel_appointment(&office.db, &ask("cancel-other"), &holder).unwrap();
    assert_eq!(
        reschedule_slots(&office, Some(&moving))
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        1
    );
}

#[test]
fn reschedule_openings_keep_other_visits_chair_reservations_busy() {
    assert_other_reservation_blocks(CHAIR, BEA);
}

#[test]
fn reschedule_openings_keep_other_visits_provider_reservations_busy() {
    assert_other_reservation_blocks(CHAIR_B, ANN);
}

#[test]
fn reschedule_openings_offer_both_half_open_edges_of_another_visit() {
    let office = office();
    let moving = moving_recall(&office);
    let other = make_patient(&office.db, "Other");
    book_recall(&office, "other", &other, CHAIR, ANN, "2026-11-09T10:30:00");
    let slots = reschedule_slots(&office, Some(&moving));
    for start in ["2026-11-09T09:30:00", "2026-11-09T11:30:00"] {
        assert_eq!(
            slots
                .iter()
                .filter(|slot| slot.0 == start && slot.1 == CHAIR && slot.2 == ANN)
                .count(),
            1
        );
    }
    for start in ["2026-11-09T09:35:00", "2026-11-09T11:25:00"] {
        assert_eq!(slots.iter().filter(|slot| slot.0 == start).count(), 0);
    }
}

#[test]
fn reschedule_openings_ignore_cancelled_reservations_of_other_visits() {
    assert_other_reservation_blocks(CHAIR, ANN);
}

#[test]
fn reschedule_openings_ignore_old_reservations_after_another_visit_moves_away() {
    let office = office();
    let moving = moving_recall(&office);
    let other = make_patient(&office.db, "Other");
    let holder = book_recall(&office, "other", &other, CHAIR, ANN, "2026-11-09T10:00:00");
    assert_eq!(
        reschedule_slots(&office, Some(&moving))
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        0
    );
    schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-other"),
        &holder,
        &schedule::TypedMove {
            starts_local: "2026-11-09T13:00:00",
            minutes: 60,
            operatory_id: CHAIR,
            provider_id: ANN,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_eq!(
        reschedule_slots(&office, Some(&moving))
            .iter()
            .filter(|slot| **slot == overlap_slot())
            .count(),
        1
    );
}

#[test]
fn reschedule_openings_exclude_the_named_visits_exam_dentist_reservation() {
    let office = office();
    let moving = schedule::book_typed_appointment(
        &office.db,
        &ask("exam-moving"),
        &typed(
            &office.patient_id,
            EXAM_TYPE,
            "2026-11-09T09:00:00",
            60,
            ANN,
            Some(ADA),
        ),
    )
    .unwrap()
    .appointment_id;
    let slots = schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: EXAM_TYPE,
            patient_id: &office.patient_id,
            minutes: 60,
            from: query_day(),
            through: query_day(),
            provider: ProviderChoice::Provider(ANN),
            exam_dentist: ExamDentistChoice::Dentist(ADA),
            except_appointment_id: Some(&moving),
        },
    )
    .unwrap()
    .slots;
    let slot = slots
        .iter()
        .find(|slot| slot.starts_local == "2026-11-09T09:05:00")
        .unwrap();
    assert_eq!(slot.operatory_id, CHAIR);
    assert_eq!(slot.provider_id, ANN);
    assert_eq!(slot.exam_dentist_id.as_deref(), Some(ADA));
}

const DOUBLE_BOOKING_REASON: &str = "Dr. Flores covers both chairs";
const OVERRIDE_ACTION: &str = "override_double_booking";
const HOLDER_START: &str = "2026-06-15T09:00:00";
const OVERLAPPING_START: &str = "2026-06-15T09:30:00";
const FREE_START: &str = "2026-06-15T11:00:00";

struct DoubleBooking {
    office: Office,
    holder_patient: String,
    holder: String,
}

fn double_booking() -> DoubleBooking {
    let office = office();
    with_second_chair(&office);
    hours(&office.db, Some(BEN), None, MONDAY, "08:00", "17:00");
    let holder_patient = make_patient(&office.db, "Holder");
    let holder = book_dentist_visit(&office, "holder", &holder_patient, HOLDER_START);
    DoubleBooking {
        office,
        holder_patient,
        holder,
    }
}

fn book_in<'a>(
    patient_id: &'a str,
    chair: &'a str,
    provider: &'a str,
    starts_local: &'a str,
    reason: Option<&'a str>,
) -> TypedBooking<'a> {
    TypedBooking {
        operatory_id: chair,
        double_booking_override: reason,
        ..typed(patient_id, DENTIST_TYPE, starts_local, 60, provider, None)
    }
}

fn try_book(
    office: &Office,
    key: &str,
    booking: &TypedBooking,
) -> Result<schedule::BookedAppointment, CommandError> {
    schedule::book_typed_appointment(&office.db, &ask(key), booking)
}

fn audit_outcomes(office: &Office, action: &str) -> Vec<String> {
    office
        .db
        .conn()
        .prepare("SELECT outcome FROM audit_event WHERE action = ?1 ORDER BY position")
        .unwrap()
        .query_map([action], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn override_audit_rows(office: &Office) -> Vec<(String, String, String, Option<String>)> {
    office
        .db
        .conn()
        .prepare(
            "SELECT outcome, target_table, target_id, patient_id FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([OVERRIDE_ACTION], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn event_reason(office: &Office, event_id: &str) -> Option<String> {
    office
        .db
        .conn()
        .query_row(
            "SELECT reason FROM appointment_event WHERE id = ?1",
            [event_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn double_booked_flags(office: &Office, appointment_id: &str) -> Vec<(String, i64)> {
    office
        .db
        .conn()
        .prepare(
            "SELECT role, double_booked FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
        )
        .unwrap()
        .query_map([appointment_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn flags(rows: &[(&str, i64)]) -> Vec<(String, i64)> {
    rows.iter()
        .map(|(role, flag)| (role.to_string(), *flag))
        .collect()
}

fn appointment_count(office: &Office) -> i64 {
    office
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM appointment", [], |row| row.get(0))
        .unwrap()
}

struct Refusal {
    role: ReservationRole,
    resource_id: String,
    conflicts: Vec<ReservationConflict>,
    overridable: bool,
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> Refusal {
    match outcome {
        Err(CommandError::Booking(BookingError::ResourceAlreadyReserved {
            role,
            resource_id,
            conflicts,
            overridable,
            ..
        })) => Refusal {
            role,
            resource_id,
            conflicts,
            overridable,
        },
        other => panic!("expected a reservation refusal, got {other:?}"),
    }
}

fn held_by(role: ReservationRole, appointment_id: &str) -> Vec<ReservationConflict> {
    vec![ReservationConflict {
        role,
        appointment_id: Some(appointment_id.to_string()),
    }]
}

fn assert_only_the_failed_audit_was_added(office: &Office, action: &str, successes: usize) {
    let outcomes = audit_outcomes(office, action);
    assert_eq!(outcomes.len(), successes + 1);
    assert_eq!(outcomes.last().map(String::as_str), Some("failed"));
    assert_eq!(
        audit_outcomes(office, OVERRIDE_ACTION),
        Vec::<String>::new()
    );
}

#[test]
fn a_provider_conflict_without_an_override_is_refused_naming_the_holder_and_writes_only_the_failed_audit()
 {
    let scenario = double_booking();
    let office = &scenario.office;
    let reservations = reservation_rows(office);
    let events = event_count(office);
    let refused = refusal(try_book(
        office,
        "colliding",
        &book_in(&office.patient_id, CHAIR_B, ADA, OVERLAPPING_START, None),
    ));
    assert_eq!(refused.role, ReservationRole::Dentist);
    assert_eq!(refused.resource_id, ADA);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Dentist, &scenario.holder)
    );
    assert!(refused.overridable);
    assert_only_the_failed_audit_was_added(office, "book_appointment", 1);
    assert_eq!(reservation_rows(office), reservations);
    assert_eq!(event_count(office), events);
    assert_eq!(appointment_count(office), 1);
}

#[test]
fn a_provider_conflict_with_an_override_books_the_visit_and_stores_the_reason_the_flag_and_one_audit_row()
 {
    let scenario = double_booking();
    let office = &scenario.office;
    let booked = try_book(
        office,
        "override",
        &book_in(
            &office.patient_id,
            CHAIR_B,
            ADA,
            OVERLAPPING_START,
            Some(DOUBLE_BOOKING_REASON),
        ),
    )
    .unwrap();
    assert_eq!(
        event_reason(office, &booked.event_id).as_deref(),
        Some(DOUBLE_BOOKING_REASON)
    );
    assert_eq!(
        double_booked_flags(office, &booked.appointment_id),
        flags(&[("dentist", 1), ("operatory", 0), ("patient", 0)])
    );
    assert_eq!(
        double_booked_flags(office, &scenario.holder),
        flags(&[("dentist", 0), ("operatory", 0), ("patient", 0)])
    );
    assert_eq!(
        override_audit_rows(office),
        vec![(
            "success".to_string(),
            "appointment".to_string(),
            booked.appointment_id.clone(),
            Some(office.patient_id.clone())
        )]
    );
    assert_eq!(
        audit_outcomes(office, "book_appointment"),
        vec!["success", "success"]
    );
}

#[test]
fn a_chair_conflict_is_refused_with_an_override_and_is_not_overridable() {
    let scenario = double_booking();
    let office = &scenario.office;
    let other = make_patient(&office.db, "Other");
    let refused = refusal(try_book(
        office,
        "chair",
        &book_in(
            &other,
            CHAIR,
            BEN,
            OVERLAPPING_START,
            Some(DOUBLE_BOOKING_REASON),
        ),
    ));
    assert_eq!(refused.role, ReservationRole::Operatory);
    assert_eq!(refused.resource_id, CHAIR);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Operatory, &scenario.holder)
    );
    assert!(!refused.overridable);
    assert_only_the_failed_audit_was_added(office, "book_appointment", 1);
    assert_eq!(appointment_count(office), 1);
}

#[test]
fn a_patient_conflict_is_refused_with_an_override_and_is_not_overridable() {
    let scenario = double_booking();
    let office = &scenario.office;
    let refused = refusal(try_book(
        office,
        "patient",
        &book_in(
            &scenario.holder_patient,
            CHAIR_B,
            BEN,
            OVERLAPPING_START,
            Some(DOUBLE_BOOKING_REASON),
        ),
    ));
    assert_eq!(refused.role, ReservationRole::Patient);
    assert_eq!(refused.resource_id, scenario.holder_patient);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Patient, &scenario.holder)
    );
    assert!(!refused.overridable);
    assert_only_the_failed_audit_was_added(office, "book_appointment", 1);
    assert_eq!(appointment_count(office), 1);
}

#[test]
fn a_blank_override_on_a_provider_conflict_requires_a_reason() {
    let scenario = double_booking();
    let office = &scenario.office;
    for (key, blank) in [("empty", ""), ("spaces", "  \t ")] {
        let refused = try_book(
            office,
            key,
            &book_in(
                &office.patient_id,
                CHAIR_B,
                ADA,
                OVERLAPPING_START,
                Some(blank),
            ),
        );
        assert!(
            matches!(
                refused,
                Err(CommandError::Booking(BookingError::OverrideReasonRequired))
            ),
            "{refused:?}"
        );
    }
    assert_eq!(appointment_count(office), 1);
    assert_eq!(
        audit_outcomes(office, OVERRIDE_ACTION),
        Vec::<String>::new()
    );
}

#[test]
fn an_override_with_no_provider_conflict_stores_nothing_and_writes_no_second_audit_row() {
    let scenario = double_booking();
    let office = &scenario.office;
    let booked = try_book(
        office,
        "free",
        &book_in(
            &office.patient_id,
            CHAIR_B,
            ADA,
            FREE_START,
            Some(DOUBLE_BOOKING_REASON),
        ),
    )
    .unwrap();
    assert_eq!(event_reason(office, &booked.event_id), None);
    assert_eq!(
        double_booked_flags(office, &booked.appointment_id),
        flags(&[("dentist", 0), ("operatory", 0), ("patient", 0)])
    );
    assert_eq!(
        audit_outcomes(office, OVERRIDE_ACTION),
        Vec::<String>::new()
    );
}

fn hygiene_exam_over_holder<'a>(office: &'a Office, reason: Option<&'a str>) -> TypedBooking<'a> {
    TypedBooking {
        operatory_id: CHAIR_B,
        double_booking_override: reason,
        ..typed(
            &office.patient_id,
            EXAM_TYPE,
            HOLDER_START,
            60,
            ANN,
            Some(ADA),
        )
    }
}

#[test]
fn the_exam_dentist_segment_overlapping_a_visit_can_be_overridden() {
    let scenario = double_booking();
    let office = &scenario.office;
    let refused = refusal(try_book(
        office,
        "exam",
        &hygiene_exam_over_holder(office, None),
    ));
    assert_eq!(refused.role, ReservationRole::Dentist);
    assert_eq!(refused.resource_id, ADA);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Dentist, &scenario.holder)
    );
    assert!(refused.overridable);
    let booked = try_book(
        office,
        "exam-override",
        &hygiene_exam_over_holder(office, Some(DOUBLE_BOOKING_REASON)),
    )
    .unwrap();
    assert_eq!(
        double_booked_flags(office, &booked.appointment_id),
        flags(&[
            ("dentist", 1),
            ("hygienist", 0),
            ("operatory", 0),
            ("patient", 0)
        ])
    );
    assert_eq!(
        event_reason(office, &booked.event_id).as_deref(),
        Some(DOUBLE_BOOKING_REASON)
    );
}

#[test]
fn naming_a_hygienist_as_the_exam_dentist_is_refused_with_an_override() {
    let scenario = double_booking();
    let office = &scenario.office;
    let refused = try_book(
        office,
        "hygienist-exam",
        &TypedBooking {
            operatory_id: CHAIR_B,
            double_booking_override: Some(DOUBLE_BOOKING_REASON),
            ..typed(
                &office.patient_id,
                EXAM_TYPE,
                HOLDER_START,
                60,
                ANN,
                Some(BEA),
            )
        },
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Booking(
                BookingError::ProviderDoesNotQualify {
                    role: ReservationRole::Dentist
                }
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(appointment_count(office), 1);
}

fn mover_beside_holder(scenario: &DoubleBooking) -> String {
    let office = &scenario.office;
    book_dentist_visit(office, "mover", &office.patient_id, FREE_START)
}

fn move_over_holder(reason: Option<&str>) -> schedule::TypedMove<'_> {
    schedule::TypedMove {
        operatory_id: CHAIR_B,
        double_booking_override: reason,
        ..move_to(OVERLAPPING_START, 60)
    }
}

#[test]
fn a_move_onto_a_provider_conflict_is_refused_then_overridden_with_the_reason_on_the_rescheduled_event()
 {
    let scenario = double_booking();
    let office = &scenario.office;
    let mover = mover_beside_holder(&scenario);
    let reservations = reservation_rows(office);
    let events = event_count(office);
    let refused = refusal(schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-refused"),
        &mover,
        &move_over_holder(None),
    ));
    assert_eq!(refused.role, ReservationRole::Dentist);
    assert_eq!(refused.resource_id, ADA);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Dentist, &scenario.holder)
    );
    assert!(refused.overridable);
    assert_eq!(reservation_rows(office), reservations);
    assert_eq!(event_count(office), events);
    assert_only_the_failed_audit_was_added(office, "reschedule_appointment", 0);
    let moved = schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-override"),
        &mover,
        &move_over_holder(Some(DOUBLE_BOOKING_REASON)),
    )
    .unwrap();
    assert_eq!(moved.appointment_id, mover);
    assert_eq!(
        event_reason(office, &moved.event_id).as_deref(),
        Some(DOUBLE_BOOKING_REASON)
    );
    assert_eq!(
        double_booked_flags(office, &mover),
        flags(&[("dentist", 1), ("operatory", 0), ("patient", 0)])
    );
    assert_eq!(
        override_audit_rows(office),
        vec![(
            "success".to_string(),
            "appointment".to_string(),
            mover.clone(),
            Some(office.patient_id.clone())
        )]
    );
}

#[test]
fn a_move_with_a_blank_override_onto_a_provider_conflict_requires_a_reason() {
    let scenario = double_booking();
    let office = &scenario.office;
    let mover = mover_beside_holder(&scenario);
    let refused = schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-blank"),
        &mover,
        &move_over_holder(Some(" ")),
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Booking(BookingError::OverrideReasonRequired))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_move_onto_a_chair_conflict_is_refused_with_an_override_and_is_not_overridable() {
    let scenario = double_booking();
    let office = &scenario.office;
    let mover = mover_beside_holder(&scenario);
    let refused = refusal(schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-chair"),
        &mover,
        &schedule::TypedMove {
            operatory_id: CHAIR,
            provider_id: BEN,
            double_booking_override: Some(DOUBLE_BOOKING_REASON),
            ..move_to(OVERLAPPING_START, 60)
        },
    ));
    assert_eq!(refused.role, ReservationRole::Operatory);
    assert_eq!(refused.resource_id, CHAIR);
    assert!(!refused.overridable);
}

#[test]
fn a_move_with_an_override_and_no_provider_conflict_leaves_the_reason_empty() {
    let scenario = double_booking();
    let office = &scenario.office;
    let mover = mover_beside_holder(&scenario);
    let moved = schedule::reschedule_typed_appointment(
        &office.db,
        &ask("move-free"),
        &mover,
        &schedule::TypedMove {
            operatory_id: CHAIR_B,
            double_booking_override: Some(DOUBLE_BOOKING_REASON),
            ..move_to("2026-06-15T13:00:00", 60)
        },
    )
    .unwrap();
    assert_eq!(event_reason(office, &moved.event_id), None);
    assert_eq!(
        audit_outcomes(office, OVERRIDE_ACTION),
        Vec::<String>::new()
    );
    assert_eq!(
        double_booked_flags(office, &mover),
        flags(&[("dentist", 0), ("operatory", 0), ("patient", 0)])
    );
}

#[test]
fn a_move_check_names_a_provider_conflict_as_overridable() {
    let scenario = double_booking();
    let office = &scenario.office;
    let mover = mover_beside_holder(&scenario);
    let checked = schedule::check_move(&office.db, &READER, &mover, &move_over_holder(None));
    let refused = refusal(checked);
    assert_eq!(refused.role, ReservationRole::Dentist);
    assert_eq!(refused.resource_id, ADA);
    assert_eq!(
        refused.conflicts,
        held_by(ReservationRole::Dentist, &scenario.holder)
    );
    assert!(refused.overridable);
}

fn insert_dentist_blockout(office: &Office) {
    execute(
        &office.db,
        "INSERT OR IGNORE INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-06-15T00:00:00.000Z')",
        [MISSING_ID, PRAKARI_ACTOR],
    );
    execute(
        &office.db,
        "INSERT INTO resource_reservation \
         (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'dentist', ?2, '2026-06-15T15:00:00.000Z', \
                 '2026-06-15T16:00:00.000Z', ?3)",
        [PRAKARI_CHICAGO_OFFICE, ADA, MISSING_ID],
    );
}

#[test]
fn a_dentist_blockout_is_refused_without_an_override_and_overridden_with_a_reason() {
    let scenario = double_booking();
    let office = &scenario.office;
    insert_dentist_blockout(office);
    let blocked_start = "2026-06-15T10:00:00";
    let refused = refusal(try_book(
        office,
        "blocked",
        &book_in(&office.patient_id, CHAIR_B, ADA, blocked_start, None),
    ));
    assert_eq!(refused.role, ReservationRole::Dentist);
    assert_eq!(refused.resource_id, ADA);
    assert_eq!(
        refused.conflicts,
        vec![ReservationConflict {
            role: ReservationRole::Dentist,
            appointment_id: None,
        }]
    );
    assert!(refused.overridable);
    assert_only_the_failed_audit_was_added(office, "book_appointment", 1);
    let booked = try_book(
        office,
        "blocked-override",
        &book_in(
            &office.patient_id,
            CHAIR_B,
            ADA,
            blocked_start,
            Some(DOUBLE_BOOKING_REASON),
        ),
    )
    .unwrap();
    assert_eq!(
        double_booked_flags(office, &booked.appointment_id),
        flags(&[("dentist", 1), ("operatory", 0), ("patient", 0)])
    );
    assert_eq!(
        event_reason(office, &booked.event_id).as_deref(),
        Some(DOUBLE_BOOKING_REASON)
    );
    assert_eq!(override_audit_rows(office).len(), 1);
}

#[test]
fn reservation_refusals_carry_the_current_provider_operatory_and_patient_names() {
    let scenario = double_booking();
    let office = &scenario.office;
    execute(
        &office.db,
        "UPDATE provider SET name = 'Renamed provider' WHERE id = ?1",
        [ADA],
    );
    execute(
        &office.db,
        "UPDATE operatory SET name = 'Renamed chair' WHERE id = ?1",
        [CHAIR],
    );
    for (key, patient, chair, provider, expected) in [
        (
            "named-provider",
            &office.patient_id,
            CHAIR_B,
            ADA,
            "Renamed provider",
        ),
        (
            "named-chair",
            &office.patient_id,
            CHAIR,
            BEN,
            "Renamed chair",
        ),
        (
            "named-patient",
            &scenario.holder_patient,
            CHAIR_B,
            BEN,
            "Holder Lovelace",
        ),
    ] {
        let result = try_book(
            office,
            key,
            &book_in(patient, chair, provider, OVERLAPPING_START, None),
        );
        match result {
            Err(CommandError::Booking(BookingError::ResourceAlreadyReserved {
                resource_name,
                ..
            })) => assert_eq!(resource_name, expected),
            other => panic!("expected a reservation refusal, got {other:?}"),
        }
    }
}

fn listed_provider(id: &str, name: &str, role: Option<&str>) -> ListedProvider {
    ListedProvider {
        id: id.to_string(),
        name: name.to_string(),
        role: role.map(str::to_string),
    }
}

#[test]
fn office_providers_list_dentists_first_then_by_name_and_leave_out_who_has_left() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_actor(&db);
    let today = local_time::local_today(&db, PRAKARI_CHICAGO_OFFICE).unwrap();
    let yesterday = today.pred_opt().unwrap();
    let tomorrow = today.succ_opt().unwrap();
    let day = |date: NaiveDate| date.format("%Y-%m-%d").to_string();
    for (id, name, role, terminated_on, from, to) in [
        (ANN, "Zed Zimmer", Some("dentist"), None, yesterday, None),
        (BEA, "Amy Archer", Some("hygienist"), None, yesterday, None),
        (CLEO, "Bob Baker", None, None, yesterday, None),
        (DEE, "Cal Cooper", Some("dentist"), None, yesterday, None),
        (
            ADA,
            "Dan Dunn",
            Some("dentist"),
            Some(yesterday),
            yesterday,
            None,
        ),
        (BEN, "Eve Early", Some("dentist"), None, tomorrow, None),
        (
            NED,
            "Fay Frost",
            Some("hygienist"),
            Some(today),
            yesterday,
            None,
        ),
        (
            PAT,
            "Gus Grant",
            Some("dentist"),
            None,
            yesterday,
            Some(today),
        ),
    ] {
        insert_prakari_provider(&db, id);
        execute(
            &db,
            "UPDATE provider SET name = ?1, provider_role = ?2, terminated_on = ?3 WHERE id = ?4",
            rusqlite::params![name, role, terminated_on.map(day), id],
        );
        insert_prakari_provider_office(
            &db,
            id,
            PRAKARI_CHICAGO_OFFICE,
            &day(from),
            to.map(day).as_deref(),
        );
    }
    insert_prakari_provider(&db, TESS);
    insert_prakari_provider_office(&db, TESS, PRAKARI_OFFICE, &day(yesterday), None);
    let listed = schedule::office_providers(&db, &READER, PRAKARI_CHICAGO_OFFICE).unwrap();
    assert_eq!(
        listed,
        vec![
            listed_provider(DEE, "Cal Cooper", Some("dentist")),
            listed_provider(ANN, "Zed Zimmer", Some("dentist")),
            listed_provider(BEA, "Amy Archer", Some("hygienist")),
            listed_provider(CLEO, "Bob Baker", None),
            listed_provider(NED, "Fay Frost", Some("hygienist")),
        ]
    );
}

#[test]
fn office_providers_need_schedule_view_at_the_office() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_user(&db, TESS_USER, "No Schedule");
    let outcome = schedule::office_providers(
        &db,
        &prakari::commands::Reader { user_id: TESS_USER },
        PRAKARI_CHICAGO_OFFICE,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
}

#[test]
fn protected_emergency_zone_in_operatory_ranks_first_books_without_override_and_suggests_next_slot_when_used()
 {
    let mut office = office();
    with_second_chair(&office);
    hours(&office.db, None, Some(CHAIR_B), TUESDAY, "08:00", "17:00");
    insert_type(
        &office.db,
        EMERGENCY_TYPE,
        "Emergency",
        None,
        Some(40),
        None,
        false,
    );
    execute(
        &office.db,
        "UPDATE appointment_type SET is_emergency = 1 WHERE id = ?1",
        [EMERGENCY_TYPE],
    );
    for weekday in [MONDAY, TUESDAY] {
        execute(
            &office.db,
            "INSERT INTO schedule_zone \
             (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, ?3, ?4, '09:00', '09:40', '2026-01-01')",
            rusqlite::params![PRAKARI_CHICAGO_OFFICE, CHAIR, EMERGENCY_TYPE, weekday],
        );
    }
    office.db.set_clock(prakari::db::Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-09T08:30:00-06:00").unwrap(),
    ));

    let first_openings = schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: EMERGENCY_TYPE,
            patient_id: &office.patient_id,
            minutes: 40,
            from: date("2026-11-09"),
            through: date("2026-11-10"),
            provider: ProviderChoice::FirstAvailable,
            exam_dentist: ExamDentistChoice::None,
            except_appointment_id: None,
        },
    )
    .unwrap();
    let first = &first_openings.slots[0];
    assert_eq!(first.starts_local, "2026-11-09T09:00:00");
    assert_eq!(first.operatory_id, CHAIR);
    assert!(first.in_matching_zone);
    let earlier_unzoned = first_openings
        .slots
        .iter()
        .find(|slot| slot.starts_local == "2026-11-09T08:00:00")
        .unwrap();
    assert!(!earlier_unzoned.in_matching_zone);

    let booked = schedule::book_typed_appointment(
        &office.db,
        &ask("book-emergency-monday"),
        &TypedBooking {
            patient_id: &office.patient_id,
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: EMERGENCY_TYPE,
            starts_local: &first.starts_local,
            minutes: 40,
            operatory_id: &first.operatory_id,
            provider_id: &first.provider_id,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    assert_eq!(booked.warnings, vec![]);

    let second_patient = make_patient(&office.db, "Acute");
    let next_openings = schedule::booking_openings(
        &office.db,
        &READER,
        &BookingOpeningsQuery {
            office_id: PRAKARI_CHICAGO_OFFICE,
            appointment_type_id: EMERGENCY_TYPE,
            patient_id: &second_patient,
            minutes: 40,
            from: date("2026-11-09"),
            through: date("2026-11-10"),
            provider: ProviderChoice::FirstAvailable,
            exam_dentist: ExamDentistChoice::None,
            except_appointment_id: None,
        },
    )
    .unwrap();
    let next = &next_openings.slots[0];
    assert_eq!(next.starts_local, "2026-11-10T09:00:00");
    assert_eq!(next.operatory_id, CHAIR);
    assert!(next.in_matching_zone);
    let monday_unzoned = next_openings
        .slots
        .iter()
        .find(|slot| slot.starts_local == "2026-11-09T09:00:00")
        .unwrap();
    assert_eq!(monday_unzoned.operatory_id, CHAIR_B);
    assert!(!monday_unzoned.in_matching_zone);
}

#[test]
fn operatory_zone_on_second_chair_selects_that_chair_ahead_of_first_chair() {
    let office = office();
    with_second_chair(&office);
    insert_type(
        &office.db,
        EMERGENCY_TYPE,
        "Emergency",
        None,
        Some(30),
        None,
        false,
    );
    execute(
        &office.db,
        "INSERT INTO schedule_zone \
         (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, ?4, '10:00', '10:40', '2026-01-01')",
        rusqlite::params![PRAKARI_CHICAGO_OFFICE, CHAIR_B, EMERGENCY_TYPE, MONDAY],
    );
    let slots = openings(
        &office,
        &office.patient_id,
        EMERGENCY_TYPE,
        30,
        ProviderChoice::Provider(ADA),
        ExamDentistChoice::None,
    );
    assert_eq!(slots.slots[0].starts_local, "2026-11-09T10:00:00");
    assert_eq!(slots.slots[0].operatory_id, CHAIR_B);
    assert!(slots.slots[0].in_matching_zone);
    let unzoned = slots
        .slots
        .iter()
        .find(|slot| slot.starts_local == "2026-11-09T08:00:00")
        .unwrap();
    assert_eq!(unzoned.operatory_id, CHAIR);
    assert!(!unzoned.in_matching_zone);
}
