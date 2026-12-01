use crate::common::*;
use prakari::commands::CommandError;
use prakari::local_time::LocalRange;
use prakari::plans::PlannedItem;
use prakari::plans::{self, AppointmentItem, Attachment, PlanTarget, PlanVersion};
use prakari::schedule::{self, BookingError, NewAppointment, Placement, ResourceSegment};

const OPERATORY: &str = "01JA0000000000000000000301";
const OCTOBER_MORNING: (&str, &str) = ("2026-10-20T09:00:00", "2026-10-20T10:00:00");
const NOVEMBER_MORNING: (&str, &str) = ("2026-11-10T09:00:00", "2026-11-10T10:00:00");
const NOVEMBER_HALF_PAST: (&str, &str) = ("2026-11-10T09:30:00", "2026-11-10T10:30:00");
const NOVEMBER_AFTERNOON: (&str, &str) = ("2026-11-10T14:00:00", "2026-11-10T15:00:00");

struct Clinic {
    books: Books,
    other_patient_id: String,
}

fn clinic() -> Clinic {
    let books = books();
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(OPERATORY))]
        {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    let (other_patient_id, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    Clinic {
        books,
        other_patient_id,
    }
}

fn range(times: (&'static str, &'static str)) -> LocalRange<'static> {
    LocalRange {
        starts_local: Some(times.0),
        ends_local: Some(times.1),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn placement(times: (&'static str, &'static str)) -> Placement<'static> {
    let visit = range(times);
    Placement {
        visit,
        operatory: Some(ResourceSegment {
            resource_id: OPERATORY,
            range: visit,
        }),
        dentist: Some(ResourceSegment {
            resource_id: PRAKARI_PROVIDER,
            range: visit,
        }),
        hygienist: None,
    }
}

fn book(
    clinic: &Clinic,
    key: &str,
    patient_id: &str,
    times: (&'static str, &'static str),
) -> String {
    let placement = placement(times);
    schedule::book_appointment(
        &clinic.books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: placement.visit,
            operatory: placement.operatory,
            dentist: placement.dentist,
            hygienist: placement.hygienist,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn reschedule(
    clinic: &Clinic,
    key: &str,
    appointment_id: &str,
    times: (&'static str, &'static str),
) -> Result<String, CommandError> {
    schedule::reschedule_appointment(
        &clinic.books.db,
        &request(key, key),
        appointment_id,
        &placement(times),
    )
    .map(|booked| booked.appointment_id)
}

fn rebook(
    clinic: &Clinic,
    key: &str,
    appointment_id: &str,
    times: (&'static str, &'static str),
) -> Result<String, CommandError> {
    schedule::rebook_appointment(
        &clinic.books.db,
        &request(key, key),
        appointment_id,
        &placement(times),
    )
    .map(|booked| booked.appointment_id)
}

fn plan_item(clinic: &Clinic) -> String {
    let items = [PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    let version_id = plans::save_plan_version(
        &clinic.books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &clinic.books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    text(
        clinic,
        "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
        &version_id,
    )
}

fn two_plan_items(clinic: &Clinic) -> (String, String) {
    let items = [
        PlannedItem {
            procedure_code_id: CODE,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        },
        PlannedItem {
            procedure_code_id: CODE,
            phase: 2,
            target: None,
            material: None,
            alloy: None,
        },
    ];
    let version_id = plans::save_plan_version(
        &clinic.books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &clinic.books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let mut ids: Vec<String> = clinic
        .books
        .db
        .conn()
        .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY id")
        .unwrap()
        .query_map([&version_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let higher = ids.pop().unwrap();
    let lower = ids.pop().unwrap();
    (lower, higher)
}

fn attach(clinic: &Clinic, key: &str, appointment_id: &str, item: AppointmentItem) {
    plans::attach_to_appointment(
        &clinic.books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item,
        },
    )
    .unwrap();
}

fn text(clinic: &Clinic, sql: &str, argument: &str) -> String {
    clinic
        .books
        .db
        .conn()
        .query_row(sql, [argument], |row| row.get(0))
        .unwrap()
}

fn number(clinic: &Clinic, sql: &str, argument: &str) -> i64 {
    clinic
        .books
        .db
        .conn()
        .query_row(sql, [argument], |row| row.get(0))
        .unwrap()
}

fn active_reservations(clinic: &Clinic, appointment_id: &str) -> Vec<(String, String, String)> {
    let mut statement = clinic
        .books
        .db
        .conn()
        .prepare(
            "SELECT role, starts_at, ends_at FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
        )
        .unwrap();
    statement
        .query_map([appointment_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn released_reservations(clinic: &Clinic, appointment_id: &str) -> i64 {
    number(
        clinic,
        "SELECT COUNT(*) FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_at IS NOT NULL AND released_command_id IS NOT NULL",
        appointment_id,
    )
}

fn items_of(clinic: &Clinic, appointment_id: &str) -> Vec<(Option<String>, Option<String>)> {
    let mut statement = clinic
        .books
        .db
        .conn()
        .prepare(
            "SELECT plan_item_id, procedure_id FROM appointment_item \
             WHERE appointment_id = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([appointment_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn status(clinic: &Clinic, appointment_id: &str) -> String {
    text(
        clinic,
        "SELECT status FROM appointment WHERE id = ?1",
        appointment_id,
    )
}

fn event_types(clinic: &Clinic, appointment_id: &str) -> Vec<String> {
    let mut statement = clinic
        .books
        .db
        .conn()
        .prepare("SELECT type FROM appointment_event WHERE appointment_id = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([appointment_id], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn count(clinic: &Clinic, sql: &str) -> i64 {
    crate::common::count(&clinic.books.db, sql)
}

fn stored_equals_rebuilt(clinic: &Clinic, appointment_id: &str) -> bool {
    let (status, confirmation, flow): (String, String, String) = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT status, confirmation, flow FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let rebuilt = schedule::rebuild_state(&clinic.books.db, appointment_id).unwrap();
    status == rebuilt.status.as_str()
        && confirmation == rebuilt.confirmation.as_str()
        && flow
            == match rebuilt.flow {
                None => "none",
                Some(step) => step.as_str(),
            }
}

fn mark_cancelled(clinic: &Clinic, appointment_id: &str) {
    let command_id = text(
        clinic,
        "SELECT created_command_id FROM resource_reservation WHERE appointment_id = ?1 LIMIT 1",
        appointment_id,
    );
    execute(
        &clinic.books.db,
        "INSERT INTO appointment_event \
         (id, position, appointment_id, type, occurred_at, user_id, command_id) \
         VALUES (?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                 ?1, 'cancelled', '2026-11-03T00:00:00.000Z', ?2, ?3)",
        [
            appointment_id,
            PRAKARI_ACTOR,
            &command_id,
            &prakari::ids::new_ulid(&clinic.books.db).unwrap(),
        ],
    );
    execute(
        &clinic.books.db,
        "UPDATE appointment SET status = 'cancelled' WHERE id = ?1",
        [appointment_id],
    );
}

fn failed_audits(clinic: &Clinic, action: &str, patient_id: &str) -> i64 {
    clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = ?1 AND outcome = 'failed' AND patient_id = ?2 AND command_id IS NULL",
            [action, patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn commands_named(clinic: &Clinic, operation: &str) -> i64 {
    number(
        clinic,
        "SELECT COUNT(*) FROM command WHERE operation = ?1",
        operation,
    )
}

#[test]
fn reschedule_appends_a_rescheduled_event_with_previous_and_new_local_times_and_offsets() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    let event: Vec<String> = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT prev_starts_local, prev_ends_local, prev_start_utc_offset, prev_end_utc_offset, \
                    new_starts_local, new_ends_local, new_start_utc_offset, new_end_utc_offset \
             FROM appointment_event WHERE appointment_id = ?1 AND type = 'rescheduled'",
            [&appointment_id],
            |row| (0..8).map(|index| row.get(index)).collect(),
        )
        .unwrap();
    assert_eq!(
        event,
        [
            "2026-10-20T09:00:00",
            "2026-10-20T10:00:00",
            "-06:00",
            "-06:00",
            "2026-11-10T09:00:00",
            "2026-11-10T10:00:00",
            "-07:00",
            "-07:00",
        ]
    );
    assert_eq!(
        event_types(&clinic, &appointment_id),
        ["booked", "rescheduled"]
    );
}

#[test]
fn reschedule_rewrites_the_appointment_intent_and_keeps_status_and_projection_matching_events() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    let stored: Vec<String> = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT starts_local, ends_local, start_utc_offset, end_utc_offset, status \
             FROM appointment WHERE id = ?1",
            [&appointment_id],
            |row| (0..5).map(|index| row.get(index)).collect(),
        )
        .unwrap();
    assert_eq!(
        stored,
        [
            "2026-11-10T09:00:00",
            "2026-11-10T10:00:00",
            "-07:00",
            "-07:00",
            "scheduled"
        ]
    );
    assert!(stored_equals_rebuilt(&clinic, &appointment_id));
    assert_eq!(count(&clinic, "SELECT COUNT(*) FROM appointment"), 1);
}

#[test]
fn reschedule_moves_each_reservation_to_the_new_instants_and_releases_the_old_ones() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    let moved = active_reservations(&clinic, &appointment_id);
    let roles: Vec<&str> = moved.iter().map(|(role, _, _)| role.as_str()).collect();
    assert_eq!(roles, ["dentist", "operatory", "patient"]);
    for (_, starts_at, ends_at) in &moved {
        assert_eq!(starts_at, "2026-11-10T16:00:00.000Z");
        assert_eq!(ends_at, "2026-11-10T17:00:00.000Z");
    }
    assert_eq!(released_reservations(&clinic, &appointment_id), 3);
    let released_by = text(
        &clinic,
        "SELECT DISTINCT released_command_id FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_at IS NOT NULL",
        &appointment_id,
    );
    let created_by = text(
        &clinic,
        "SELECT DISTINCT created_command_id FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_at IS NULL",
        &appointment_id,
    );
    assert_eq!(released_by, created_by);
    assert_eq!(
        text(
            &clinic,
            "SELECT operation FROM command WHERE id = ?1",
            &released_by
        ),
        "reschedule_appointment"
    );
}

#[test]
fn reschedule_leaves_the_appointment_item_rows_in_place() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    let item_id = plan_item(&clinic);
    attach(
        &clinic,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    );
    let before = items_of(&clinic, &appointment_id);
    reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    assert_eq!(items_of(&clinic, &appointment_id), before);
    assert_eq!(before, [(Some(item_id), None)]);
}

#[test]
fn reschedule_may_move_into_a_slot_that_overlaps_its_own_old_reservations() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    reschedule(&clinic, "move", &appointment_id, NOVEMBER_HALF_PAST).unwrap();
    let moved = active_reservations(&clinic, &appointment_id);
    assert_eq!(moved.len(), 3);
    assert!(
        moved
            .iter()
            .all(|(_, starts_at, _)| starts_at == "2026-11-10T16:30:00.000Z")
    );
}

#[test]
fn reschedule_into_a_slot_held_by_another_appointment_aborts_whole() {
    let clinic = clinic();
    let blocker = book(
        &clinic,
        "blocker",
        &clinic.books.patient_id,
        NOVEMBER_MORNING,
    );
    let moving = book(
        &clinic,
        "moving",
        &clinic.other_patient_id,
        NOVEMBER_AFTERNOON,
    );
    let reservations_before = active_reservations(&clinic, &moving);
    let outcome = reschedule(&clinic, "move", &moving, NOVEMBER_HALF_PAST);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(
                BookingError::ResourceAlreadyReserved { .. }
            ))
        ),
        "{outcome:?}"
    );
    assert_eq!(active_reservations(&clinic, &moving), reservations_before);
    assert_eq!(released_reservations(&clinic, &moving), 0);
    assert_eq!(event_types(&clinic, &moving), ["booked"]);
    assert_eq!(
        text(
            &clinic,
            "SELECT starts_local FROM appointment WHERE id = ?1",
            &moving
        ),
        NOVEMBER_AFTERNOON.0
    );
    assert_eq!(commands_named(&clinic, "reschedule_appointment"), 0);
    assert_eq!(
        failed_audits(&clinic, "reschedule_appointment", &clinic.other_patient_id),
        1
    );
    assert_eq!(active_reservations(&clinic, &blocker).len(), 3);
}

#[test]
fn reschedule_is_validated_like_a_booking_so_a_missing_availability_rule_aborts_it() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    execute(&clinic.books.db, "DELETE FROM availability_rule", []);
    let outcome = reschedule(&clinic, "move", &appointment_id, NOVEMBER_AFTERNOON);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(BookingError::NotAvailable { .. }))
        ),
        "{outcome:?}"
    );
    assert_eq!(active_reservations(&clinic, &appointment_id).len(), 3);
    assert_eq!(event_types(&clinic, &appointment_id), ["booked"]);
}

#[test]
fn reschedule_of_an_unknown_or_cancelled_appointment_is_refused() {
    let clinic = clinic();
    let unknown = reschedule(
        &clinic,
        "unknown",
        "01JA0000000000000000000999",
        NOVEMBER_MORNING,
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Booking(BookingError::UnknownAppointment))
    ));
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    mark_cancelled(&clinic, &appointment_id);
    let cancelled = reschedule(&clinic, "cancelled", &appointment_id, NOVEMBER_MORNING);
    assert!(matches!(
        cancelled,
        Err(CommandError::Booking(BookingError::AppointmentNotScheduled))
    ));
    assert_eq!(commands_named(&clinic, "reschedule_appointment"), 0);
}

#[test]
fn rescheduling_twice_with_the_same_key_appends_one_event() {
    let clinic = clinic();
    let appointment_id = book(&clinic, "book", &clinic.books.patient_id, OCTOBER_MORNING);
    let first = reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    let second = reschedule(&clinic, "move", &appointment_id, NOVEMBER_MORNING).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        event_types(&clinic, &appointment_id),
        ["booked", "rescheduled"]
    );
}

#[test]
fn rebook_cancels_the_old_appointment_with_a_cancelled_event_and_status() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert_eq!(status(&clinic, &old_id), "cancelled");
    assert_eq!(event_types(&clinic, &old_id), ["booked", "cancelled"]);
    let reason: Option<String> = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT reason FROM appointment_event WHERE appointment_id = ?1 AND type = 'cancelled'",
            [&old_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reason, None);
    assert!(stored_equals_rebuilt(&clinic, &old_id));
}

#[test]
fn rebook_releases_every_reservation_of_the_old_appointment() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert!(active_reservations(&clinic, &old_id).is_empty());
    assert_eq!(released_reservations(&clinic, &old_id), 3);
}

#[test]
fn rebook_creates_a_new_scheduled_appointment_that_replaces_the_old_one() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let new_id = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert_ne!(new_id, old_id);
    let (replaces, chart_id, office_id, starts_local, status): (
        String,
        String,
        String,
        String,
        String,
    ) = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT replaces_appointment_id, chart_id, office_id, starts_local, status \
                 FROM appointment WHERE id = ?1",
            [&new_id],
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
    assert_eq!(replaces, old_id);
    assert_eq!(chart_id, clinic.books.chart_id);
    assert_eq!(office_id, PRAKARI_OFFICE);
    assert_eq!(starts_local, NOVEMBER_AFTERNOON.0);
    assert_eq!(status, "scheduled");
    assert_eq!(event_types(&clinic, &new_id), ["booked"]);
    assert_eq!(active_reservations(&clinic, &new_id).len(), 3);
    assert!(stored_equals_rebuilt(&clinic, &new_id));
}

#[test]
fn rebook_carries_plan_items_to_the_new_appointment_and_not_procedures() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let item_id = plan_item(&clinic);
    attach(
        &clinic,
        "attach-plan",
        &old_id,
        AppointmentItem::PlanItem(&item_id),
    );
    let procedure_id = complete_on(
        &clinic.books.db,
        "complete",
        &clinic.books.chart_id,
        CODE,
        service_date(),
    );
    attach(
        &clinic,
        "attach-procedure",
        &old_id,
        AppointmentItem::Procedure(&procedure_id),
    );
    let new_id = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert_eq!(items_of(&clinic, &new_id), [(Some(item_id.clone()), None)]);
    assert_eq!(
        items_of(&clinic, &old_id),
        [(Some(item_id), None), (None, Some(procedure_id))]
    );
}

#[test]
fn rebook_carries_plan_items_in_the_order_they_were_attached() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let (lower, higher) = two_plan_items(&clinic);
    attach(
        &clinic,
        "attach-higher",
        &old_id,
        AppointmentItem::PlanItem(&higher),
    );
    attach(
        &clinic,
        "attach-lower",
        &old_id,
        AppointmentItem::PlanItem(&lower),
    );
    let new_id = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert_eq!(
        items_of(&clinic, &new_id),
        [(Some(higher.clone()), None), (Some(lower.clone()), None)]
    );
    assert_eq!(
        items_of(&clinic, &old_id),
        [(Some(higher), None), (Some(lower), None)]
    );
}

#[test]
fn rebook_into_the_old_slot_succeeds_because_the_old_reservations_are_released_first() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let new_id = rebook(&clinic, "rebook", &old_id, NOVEMBER_MORNING).unwrap();
    assert_eq!(active_reservations(&clinic, &new_id).len(), 3);
}

#[test]
fn rebook_into_a_conflicting_slot_aborts_whole_and_leaves_the_old_appointment_scheduled() {
    let clinic = clinic();
    book(
        &clinic,
        "blocker",
        &clinic.other_patient_id,
        NOVEMBER_AFTERNOON,
    );
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let outcome = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON);
    assert!(
        matches!(
            outcome,
            Err(CommandError::Booking(
                BookingError::ResourceAlreadyReserved { .. }
            ))
        ),
        "{outcome:?}"
    );
    assert_eq!(status(&clinic, &old_id), "scheduled");
    assert_eq!(event_types(&clinic, &old_id), ["booked"]);
    assert_eq!(active_reservations(&clinic, &old_id).len(), 3);
    assert_eq!(count(&clinic, "SELECT COUNT(*) FROM appointment"), 2);
    assert_eq!(commands_named(&clinic, "rebook_appointment"), 0);
    assert_eq!(
        failed_audits(&clinic, "rebook_appointment", &clinic.books.patient_id),
        1
    );
}

#[test]
fn an_appointment_a_replacement_points_at_drops_off_the_cancelled_list() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    let list = schedule::cancelled_list(&clinic.books.db, &READER).unwrap();
    assert!(!list.contains(&old_id), "{list:?}");
}

#[test]
fn a_plain_cancelled_appointment_stays_on_the_cancelled_list_and_a_scheduled_one_is_not_on_it() {
    let clinic = clinic();
    let cancelled = book(
        &clinic,
        "cancelled",
        &clinic.books.patient_id,
        NOVEMBER_MORNING,
    );
    mark_cancelled(&clinic, &cancelled);
    let scheduled = book(
        &clinic,
        "scheduled",
        &clinic.other_patient_id,
        NOVEMBER_AFTERNOON,
    );
    let list = schedule::cancelled_list(&clinic.books.db, &READER).unwrap();
    assert_eq!(list, [cancelled]);
    assert!(!list.contains(&scheduled));
}

#[test]
fn a_no_show_stays_on_the_list_until_a_replacement_points_at_it() {
    let clinic = clinic();
    let missed = book(
        &clinic,
        "missed",
        &clinic.books.patient_id,
        NOVEMBER_MORNING,
    );
    execute(
        &clinic.books.db,
        "UPDATE appointment SET status = 'no-show' WHERE id = ?1",
        [&missed],
    );
    assert_eq!(
        schedule::cancelled_list(&clinic.books.db, &READER).unwrap(),
        std::slice::from_ref(&missed)
    );
    rebook(&clinic, "rebook", &missed, NOVEMBER_AFTERNOON).unwrap();
    assert!(
        schedule::cancelled_list(&clinic.books.db, &READER)
            .unwrap()
            .is_empty()
    );
    assert_eq!(status(&clinic, &missed), "no-show");
}

#[test]
fn rebooking_an_already_cancelled_appointment_does_not_cancel_it_twice() {
    let clinic = clinic();
    let cancelled = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    mark_cancelled(&clinic, &cancelled);
    rebook(&clinic, "rebook", &cancelled, NOVEMBER_AFTERNOON).unwrap();
    assert_eq!(event_types(&clinic, &cancelled), ["booked", "cancelled"]);
    assert!(
        schedule::cancelled_list(&clinic.books.db, &READER)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn rebooking_a_completed_or_already_replaced_appointment_is_refused() {
    let clinic = clinic();
    let completed = book(
        &clinic,
        "completed",
        &clinic.books.patient_id,
        NOVEMBER_MORNING,
    );
    execute(
        &clinic.books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&completed],
    );
    let outcome = rebook(&clinic, "rebook-completed", &completed, NOVEMBER_AFTERNOON);
    assert!(matches!(
        outcome,
        Err(CommandError::Booking(BookingError::AppointmentCompleted))
    ));
    let replaced = book(
        &clinic,
        "replaced",
        &clinic.other_patient_id,
        NOVEMBER_AFTERNOON,
    );
    rebook(
        &clinic,
        "first",
        &replaced,
        ("2026-11-12T09:00:00", "2026-11-12T10:00:00"),
    )
    .unwrap();
    let second = rebook(
        &clinic,
        "second",
        &replaced,
        ("2026-11-13T09:00:00", "2026-11-13T10:00:00"),
    );
    assert!(matches!(
        second,
        Err(CommandError::Booking(BookingError::AlreadyReplaced))
    ));
    assert_eq!(count(&clinic, "SELECT COUNT(*) FROM appointment"), 3);
}

#[test]
fn rebook_writes_one_success_audit_naming_the_new_appointment_and_patient() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let new_id = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    let audited: i64 = clinic
        .books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'rebook_appointment' AND outcome = 'success' \
               AND target_table = 'appointment' AND target_id = ?1 AND patient_id = ?2",
            [&new_id, &clinic.books.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited, 1);
}

#[test]
fn rebooking_twice_with_the_same_key_creates_one_replacement() {
    let clinic = clinic();
    let old_id = book(&clinic, "book", &clinic.books.patient_id, NOVEMBER_MORNING);
    let first = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    let second = rebook(&clinic, "rebook", &old_id, NOVEMBER_AFTERNOON).unwrap();
    assert_eq!(first, second);
    assert_eq!(count(&clinic, "SELECT COUNT(*) FROM appointment"), 2);
}
