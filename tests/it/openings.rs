use crate::common::*;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use prakari::availability::Segment;
use prakari::commands::{CommandError, Reader};
use prakari::db::Db;
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::preference_zones::{self, Opening, OpeningSearch, Resource};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const MONDAY: i64 = 1;
const NOVEMBER_NINTH: &str = "2026-11-09";
const MOUNTAIN_OFFSET_HOURS: i64 = 7;
const TECHNICIAN: &str = "01JA0000000000000000000071";

struct Desk {
    db: Db,
    patient_id: String,
}

fn monday_ninth() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
}

fn utc(hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, 9)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        + Duration::hours(MOUNTAIN_OFFSET_HOURS)
}

fn stretch(start_hour: u32, start_minute: u32, end_hour: u32, end_minute: u32) -> Segment {
    Segment {
        starts_at: utc(start_hour, start_minute),
        ends_at: utc(end_hour, end_minute),
    }
}

fn provider(id: &str) -> Resource {
    Resource::Provider(id.to_string())
}

fn operatory() -> Resource {
    Resource::Operatory(PRAKARI_OPERATORY.to_string())
}

fn open_monday(db: &Db, resource: &Resource) {
    let (provider_id, operatory_id) = match resource {
        Resource::Provider(id) => (Some(id.as_str()), None),
        Resource::Operatory(id) => (None, Some(id.as_str())),
    };
    insert_prakari_availability_rule(
        db,
        &WeeklyRule {
            office_id: PRAKARI_OFFICE,
            provider_id,
            operatory_id,
            weekday: MONDAY,
            start_time: "08:00",
            end_time: "17:00",
            effective_from: "2026-01-01",
            effective_to: None,
        },
    );
}

fn add_provider(db: &Db, id: &str) {
    insert_prakari_provider(db, id);
    insert_prakari_provider_office(db, id, PRAKARI_OFFICE, "2026-01-01", None);
    open_monday(db, &provider(id));
}

fn desk() -> Desk {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    add_provider(&db, PRAKARI_PROVIDER);
    add_provider(&db, PRAKARI_OTHER_PROVIDER);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    open_monday(&db, &operatory());
    let (patient_id, _) = new_patient(&db, "ada", "Ada", "Lovelace");
    Desk { db, patient_id }
}

fn search<'a>(length_minutes: i64, resources: &'a [Resource]) -> OpeningSearch<'a> {
    OpeningSearch {
        office_id: PRAKARI_OFFICE,
        appointment_type_id: None,
        from: monday_ninth(),
        through: monday_ninth(),
        length_minutes,
        resources,
    }
}

fn found(desk: &Desk, search: &OpeningSearch) -> Vec<Opening> {
    preference_zones::find_openings(&desk.db, &READER, search).unwrap()
}

fn stretches(openings: &[Opening]) -> Vec<Segment> {
    openings.iter().map(|opening| opening.segment).collect()
}

fn resources_of(openings: &[Opening]) -> Vec<Resource> {
    openings
        .iter()
        .map(|opening| opening.resource.clone())
        .collect()
}

const FORMER: &str = "01JA0000000000000000000032";
const OUTSIDER: &str = "01JA0000000000000000000033";
const RETIRING: &str = "01JA0000000000000000000034";
const STARTING: &str = "01JA0000000000000000000035";

fn utc_on(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, day)
        .unwrap()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        + Duration::hours(MOUNTAIN_OFFSET_HOURS)
}

fn stretch_on(
    day: u32,
    start_hour: u32,
    start_minute: u32,
    end_hour: u32,
    end_minute: u32,
) -> Segment {
    Segment {
        starts_at: utc_on(day, start_hour, start_minute),
        ends_at: utc_on(day, end_hour, end_minute),
    }
}

fn between<'a>(from_day: u32, through_day: u32, resources: &'a [Resource]) -> OpeningSearch<'a> {
    OpeningSearch {
        from: NaiveDate::from_ymd_opt(2026, 11, from_day).unwrap(),
        through: NaiveDate::from_ymd_opt(2026, 11, through_day).unwrap(),
        ..search(60, resources)
    }
}

fn stretches_for(openings: &[Opening], resource: &Resource) -> Vec<Segment> {
    openings
        .iter()
        .filter(|opening| &opening.resource == resource)
        .map(|opening| opening.segment)
        .collect()
}

fn local_visit(starts: &str, ends: &str) -> (String, String) {
    (
        format!("{NOVEMBER_NINTH}T{starts}:00"),
        format!("{NOVEMBER_NINTH}T{ends}:00"),
    )
}

fn book(desk: &Desk, key: &str, starts: &str, ends: &str) {
    let times = local_visit(starts, ends);
    let visit = LocalRange {
        starts_local: Some(&times.0),
        ends_local: Some(&times.1),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit,
        })
    };
    schedule::book_appointment(
        &desk.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &desk.patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: segment(PRAKARI_OPERATORY),
            dentist: segment(PRAKARI_PROVIDER),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
}

#[derive(Debug, PartialEq, Eq)]
struct OpeningAudit {
    user_id: String,
    action: String,
    target_table: String,
    target_id: String,
    patient_id: Option<String>,
    outcome: String,
    permission: Option<String>,
}

fn audits(db: &Db) -> Vec<OpeningAudit> {
    db.conn()
        .prepare(
            "SELECT user_id, action, target_table, target_id, patient_id, outcome, permission \
             FROM audit_event ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok(OpeningAudit {
                user_id: row.get(0)?,
                action: row.get(1)?,
                target_table: row.get(2)?,
                target_id: row.get(3)?,
                patient_id: row.get(4)?,
                outcome: row.get(5)?,
                permission: row.get(6)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn opening_audit(user_id: &str, outcome: &str, permission: Option<&str>) -> OpeningAudit {
    OpeningAudit {
        user_id: user_id.to_string(),
        action: "find_openings".to_string(),
        target_table: "office".to_string(),
        target_id: PRAKARI_OFFICE.to_string(),
        patient_id: None,
        outcome: outcome.to_string(),
        permission: permission.map(str::to_string),
    }
}

#[test]
fn a_user_without_schedule_view_is_refused_and_the_denial_is_audited() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, TECHNICIAN, "Technical Support", "it");
    let refused = preference_zones::find_openings(
        &db,
        &Reader {
            user_id: TECHNICIAN,
        },
        &search(30, &[]),
    );
    assert!(matches!(
        refused,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleView
        })
    ));
    assert_eq!(
        audits(&db),
        vec![opening_audit(TECHNICIAN, "denied", Some("schedule.view"))]
    );
}

#[test]
fn a_permitted_search_writes_one_success_audit_on_the_office() {
    let desk = desk();
    let openings = found(&desk, &search(60, &[]));
    assert!(!openings.is_empty());
    let reads: Vec<_> = audits(&desk.db)
        .into_iter()
        .filter(|row| row.action == "find_openings")
        .collect();
    assert_eq!(reads, vec![opening_audit(PRAKARI_ACTOR, "success", None)]);
}

#[test]
fn thirty_sixty_and_ninety_minute_searches_keep_only_gaps_at_least_that_long() {
    let desk = desk();
    book(&desk, "early-gap", "08:45", "09:00");
    book(&desk, "later-gap", "10:15", "10:30");
    let chair = [operatory()];
    let thirty = stretches(&found(&desk, &search(30, &chair)));
    let sixty = stretches(&found(&desk, &search(60, &chair)));
    let ninety = stretches(&found(&desk, &search(90, &chair)));
    assert_eq!(
        thirty,
        vec![
            stretch(8, 0, 8, 45),
            stretch(9, 0, 10, 15),
            stretch(10, 30, 17, 0),
        ]
    );
    assert_eq!(sixty, vec![stretch(9, 0, 10, 15), stretch(10, 30, 17, 0)]);
    assert_eq!(ninety, vec![stretch(10, 30, 17, 0)]);
}

#[test]
fn a_booked_slot_is_not_an_opening() {
    let desk = desk();
    book(&desk, "booked", "09:00", "10:00");
    let booked = stretch(9, 0, 10, 0);
    let openings = found(&desk, &search(30, &[operatory()]));
    assert!(openings.iter().all(|opening| {
        opening.segment.ends_at <= booked.starts_at || opening.segment.starts_at >= booked.ends_at
    }));
    assert_eq!(
        stretches(&openings),
        vec![stretch(8, 0, 9, 0), stretch(10, 0, 17, 0)]
    );
}

#[test]
fn filtering_by_provider_returns_only_that_providers_openings() {
    let desk = desk();
    let amy = provider(PRAKARI_PROVIDER);
    let bea = provider(PRAKARI_OTHER_PROVIDER);
    let filtered = found(&desk, &search(60, std::slice::from_ref(&bea)));
    assert_eq!(resources_of(&filtered), vec![bea.clone()]);
    assert_eq!(stretches(&filtered), vec![stretch(8, 0, 17, 0)]);
    let both = found(&desk, &search(60, &[amy.clone(), bea.clone()]));
    assert_eq!(resources_of(&both), vec![amy, bea]);
}

#[test]
fn a_search_without_providers_lists_operatories_then_providers_with_hours() {
    let desk = desk();
    let openings = found(&desk, &search(60, &[]));
    assert_eq!(
        resources_of(&openings),
        vec![
            operatory(),
            provider(PRAKARI_PROVIDER),
            provider(PRAKARI_OTHER_PROVIDER),
        ]
    );
    assert!(
        openings
            .iter()
            .all(|opening| opening.segment == stretch(8, 0, 17, 0) && !opening.in_matching_zone)
    );
}

#[test]
fn a_provider_whose_only_rule_ended_before_the_day_is_not_searched() {
    let desk = desk();
    insert_prakari_provider(&desk.db, FORMER);
    insert_prakari_provider_office(&desk.db, FORMER, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_availability_rule(
        &desk.db,
        &WeeklyRule {
            effective_to: Some(NOVEMBER_NINTH),
            ..monday_hours(FORMER)
        },
    );
    let resources = resources_of(&found(&desk, &search(60, &[])));
    assert!(!resources.contains(&provider(FORMER)));
    assert!(resources.contains(&provider(PRAKARI_PROVIDER)));
}

#[test]
fn a_provider_whose_rule_starts_mid_search_is_found_only_from_that_day() {
    let desk = desk();
    insert_prakari_provider(&desk.db, STARTING);
    insert_prakari_provider_office(&desk.db, STARTING, PRAKARI_OFFICE, "2026-01-01", None);
    insert_prakari_availability_rule(
        &desk.db,
        &WeeklyRule {
            effective_from: "2026-11-16",
            ..monday_hours(STARTING)
        },
    );
    assert_eq!(
        stretches_for(&found(&desk, &between(9, 16, &[])), &provider(STARTING)),
        vec![stretch_on(16, 8, 0, 17, 0)]
    );
}

#[test]
fn a_provider_who_is_not_an_office_member_is_not_searched() {
    let desk = desk();
    insert_prakari_provider(&desk.db, OUTSIDER);
    open_monday(&desk.db, &provider(OUTSIDER));
    insert_prakari_provider(&desk.db, FORMER);
    insert_prakari_provider_office(
        &desk.db,
        FORMER,
        PRAKARI_OFFICE,
        "2026-01-01",
        Some(NOVEMBER_NINTH),
    );
    open_monday(&desk.db, &provider(FORMER));
    let resources = resources_of(&found(&desk, &search(60, &[])));
    assert!(!resources.contains(&provider(OUTSIDER)));
    assert!(!resources.contains(&provider(FORMER)));
    assert!(resources.contains(&provider(PRAKARI_PROVIDER)));
}

#[test]
fn a_provider_terminated_mid_range_has_no_openings_after_termination() {
    let desk = desk();
    add_provider(&desk.db, RETIRING);
    execute(
        &desk.db,
        "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
        [NOVEMBER_NINTH, RETIRING],
    );
    let retiring = provider(RETIRING);
    assert_eq!(
        stretches_for(&found(&desk, &between(9, 16, &[])), &retiring),
        vec![stretch_on(9, 8, 0, 17, 0)]
    );
}

fn monday_hours(provider_id: &str) -> WeeklyRule<'_> {
    WeeklyRule {
        office_id: PRAKARI_OFFICE,
        provider_id: Some(provider_id),
        operatory_id: None,
        weekday: MONDAY,
        start_time: "08:00",
        end_time: "17:00",
        effective_from: "2026-01-01",
        effective_to: None,
    }
}
