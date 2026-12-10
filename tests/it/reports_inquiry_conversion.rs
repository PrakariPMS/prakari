use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::online_intake::{
    self, AcceptWebIntakeRequest, OnlineBookingRuleInput, WebIntakeSubmission,
};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::referrals::{self, NewIncomingReferral, ReferralDirection, ReferralProviderInput};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const NORTH_CHAIR: &str = "01JA0000000000000000000801";
const SOUTH_CHAIR: &str = "01JA0000000000000000000802";
const APPT_TYPE: &str = "01JA0000000000000000000810";

fn setup_conversion_books() -> Books {
    let mut books = books();
    let noon = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 10, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(noon));
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes)
         VALUES (?1, ?2, 'New Patient Exam', '#336699', 'dentist', 60)",
        [APPT_TYPE, PRAKARI_PRACTICE],
    );
    insert_prakari_chicago_office(&books.db);
    for (office_id, operatory_id) in [(NORTH, NORTH_CHAIR), (SOUTH, SOUTH_CHAIR)] {
        insert_prakari_operatory(&books.db, operatory_id, office_id);
        insert_prakari_provider_office(&books.db, PRAKARI_PROVIDER, office_id, "2020-01-01", None);
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: Some(PRAKARI_PROVIDER),
                    operatory_id: None,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: None,
                    operatory_id: Some(operatory_id),
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
        online_intake::set_online_booking_rule(
            &books.db,
            &request(&format!("rule-{office_id}"), office_id),
            &OnlineBookingRuleInput {
                office_id,
                appointment_type_id: APPT_TYPE,
                enabled: true,
                earliest_time: "08:00",
                latest_time: "17:00",
                require_in_network: false,
                require_pre_arrival_forms: false,
            },
        )
        .unwrap();
    }
    books
}

fn new_pt_at(books: &Books, key: &str, first: &str, last: &str, office_id: &str) -> String {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-p"), key),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        &books.db,
        &request(&format!("{key}-pt"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap()
}

fn book_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    day: &str,
    completed: bool,
) -> String {
    let starts = format!("{day}T09:00:00");
    let ends = format!("{day}T10:00:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let id = schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: Some(APPT_TYPE),
        },
    )
    .unwrap()
    .appointment_id;
    if completed {
        execute(
            &books.db,
            "UPDATE appointment SET status = 'completed' WHERE id = ?1",
            [&id],
        );
    }
    id
}

fn run_conv(books: &Books, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, &READER, "inquiry_conversion", request).unwrap()
}

#[test]
fn inquiry_conversion_tracks_web_intake_and_incoming_referral_funnel_with_drills() {
    let books = setup_conversion_books();

    // 4 Web intake requests in NORTH (Nov 2026): pending, declined, accepted (booked only), accepted & completed.
    let sub = |key: &str, first: &str, last: &str, office_id: &str| {
        online_intake::submit_web_intake_request(
            &books.db,
            &request(key, key),
            &WebIntakeSubmission {
                office_id,
                first_name: first,
                last_name: last,
                birth_date: date("1991-05-01"),
                mobile_phone: Some("555-0100"),
                email: None,
                chief_concern: None,
                requested_appointment_type_id: APPT_TYPE,
                requested_provider_id: Some(PRAKARI_PROVIDER),
                requested_starts_local: Some("2026-11-12T09:00:00"),
                insurance_plan_id: None,
                member_id: None,
                group_number: None,
                card_front_base64: None,
                card_back_base64: None,
                pre_arrival_forms_completed: false,
            },
        )
        .unwrap()
    };

    let _w_pending = sub("w-pend", "Paula", "Pending", NORTH);
    let w_declined = sub("w-dec", "Derek", "Declined", NORTH);
    online_intake::decline_web_intake_request(
        &books.db,
        &request("w-dec-act", "w-dec-act"),
        &w_declined.id,
    )
    .unwrap();
    let w_booked = sub("w-book", "Bella", "Booked", NORTH);
    online_intake::accept_web_intake_request(
        &books.db,
        &request("w-book-act", "w-book-act"),
        &AcceptWebIntakeRequest {
            request_id: &w_booked.id,
            starts_local: "2026-11-18T09:00:00",
            minutes: 60,
            operatory_id: NORTH_CHAIR,
            provider_id: Some(PRAKARI_PROVIDER),
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    )
    .unwrap();
    let w_attended = sub("w-att", "Adam", "Attended", NORTH);
    let accepted_att = online_intake::accept_web_intake_request(
        &books.db,
        &request("w-att-act", "w-att-act"),
        &AcceptWebIntakeRequest {
            request_id: &w_attended.id,
            starts_local: "2026-11-14T09:00:00",
            minutes: 60,
            operatory_id: NORTH_CHAIR,
            provider_id: Some(PRAKARI_PROVIDER),
            exam_dentist_id: None,
            double_booking_override: None,
            reliability_override: None,
        },
    )
    .unwrap();
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&accepted_att.appointment_id],
    );
    // Out of scope (SOUTH) excluded when filtering NORTH.
    let _w_south = sub("w-sth", "Sam", "South", SOUTH);

    // 3 Incoming referrals in NORTH (Nov 2026): pending, booked, attended.
    let specialist = referrals::set_referral_provider(
        &books.db,
        &request("ref-prov", "ref-prov"),
        &ReferralProviderInput {
            id: None,
            name: "Dr. Kim",
            specialty: "Endodontics",
            practice_name: None,
            phone: None,
            email: None,
            direction: ReferralDirection::Both,
            retired: false,
        },
    )
    .unwrap();
    let r_pend = new_pt_at(&books, "rp", "Rita", "RefPend", NORTH);
    let r_book = new_pt_at(&books, "rb", "Rob", "RefBook", NORTH);
    let r_att = new_pt_at(&books, "ra", "Rose", "RefAtt", NORTH);
    for (idx, pat) in [&r_pend, &r_book, &r_att].into_iter().enumerate() {
        referrals::record_incoming_referral(
            &books.db,
            &request(&format!("ref-{idx}"), "ref"),
            &NewIncomingReferral {
                patient_id: pat,
                referring_provider_id: &specialist.id,
                reason: Some("Root canal consult"),
                received_on: Some(date("2026-11-05")),
            },
        )
        .unwrap();
    }
    book_at(
        &books,
        "rb-visit",
        &r_book,
        NORTH,
        NORTH_CHAIR,
        "2026-11-19",
        false,
    );
    book_at(
        &books,
        "ra-visit",
        &r_att,
        NORTH,
        NORTH_CHAIR,
        "2026-11-09",
        true,
    );

    let req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        office_id: Some(NORTH.to_string()),
        ..ReportRequest::default()
    };
    let report = run_conv(&books, &req);
    assert_eq!(report.rows.len(), 2);
    // Web intake: 4 inquiries, 2 booked, 1 attended, 1 declined, 1 pending => 50%, 25%.
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Online intake requests".to_string()),
            Cell::Number(4),
            Cell::Number(2),
            Cell::Number(1),
            Cell::Number(1),
            Cell::Number(1),
            Cell::Number(5_000),
            Cell::Number(2_500),
        ]
    );
    // Referrals: 3 inquiries, 2 booked, 1 attended, 0 declined, 1 pending => 66.67%, 33.33%.
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Incoming referrals".to_string()),
            Cell::Number(3),
            Cell::Number(2),
            Cell::Number(1),
            Cell::Number(0),
            Cell::Number(1),
            Cell::Number(6_667),
            Cell::Number(3_333),
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(7),
            Cell::Number(4),
            Cell::Number(2),
            Cell::Number(1),
            Cell::Number(2),
            Cell::Number(5_714),
            Cell::Number(2_857),
        ])
    );

    let drill_web = run_conv(
        &books,
        &ReportRequest {
            drill: Some("channel:web_intake".to_string()),
            ..req.clone()
        },
    );
    assert!(drill_web.drilled);
    assert_eq!(drill_web.rows.len(), 4);
    let att_row = drill_web
        .rows
        .iter()
        .find(|r| r.key == w_attended.id)
        .unwrap();
    assert_eq!(att_row.cells[3], Cell::Text("Attended".to_string()));
    assert_eq!(att_row.cells[4], Cell::Text("2026-11-14".to_string()));
    assert!(att_row.patient_id.is_some());

    let bad = catalog::run_report(
        &books.db,
        &READER,
        "inquiry_conversion",
        &ReportRequest {
            drill: Some("channel:walk_in".to_string()),
            ..req
        },
    );
    assert!(matches!(bad, Err(ReportError::Invalid("drill"))));

    let denied_user = "01JA0000000000000000000899";
    insert_user(&books.db, denied_user, "No Rep");
    create_role(
        &books.db,
        denied_user,
        "No Rep",
        &[Permission::ScheduleView],
    );
    assign_role(&books.db, denied_user, denied_user, None);
    let denied = catalog::run_report(
        &books.db,
        &Reader {
            user_id: denied_user,
        },
        "inquiry_conversion",
        &ReportRequest::default(),
    );
    assert!(denied.is_err());
}
