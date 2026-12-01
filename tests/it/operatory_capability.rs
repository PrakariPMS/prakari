use crate::common::*;
use prakari::db::Db;

const CHAIR_ONE: &str = "01JA0000000000000000000E01";
const CHAIR_TWO: &str = "01JA0000000000000000000E02";
const CHAIR_THREE: &str = "01JA0000000000000000000E03";
const EXTRACTION_TYPE: &str = "01JA0000000000000000000F01";
const CROWN_TYPE: &str = "01JA0000000000000000000F02";
const EXAM_TYPE: &str = "01JA0000000000000000000F03";
const SURGERY_VISIT: &str = "01JA0000000000000000000G01";
const CROWN_VISIT: &str = "01JA0000000000000000000G02";
const EXAM_VISIT: &str = "01JA0000000000000000000G03";
const UNTYPED_VISIT: &str = "01JA0000000000000000000G04";
const COMMAND: &str = "01JA0000000000000000000H01";
const NOT_CAPABLE: &str = "operatory_not_capable";

fn clinic() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    for chair in [CHAIR_ONE, CHAIR_TWO, CHAIR_THREE] {
        insert_prakari_operatory(&db, chair, PRAKARI_OFFICE);
    }
    insert_prakari_actor(&db);
    execute(
        &db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-06-15T00:00:00.000Z')",
        [COMMAND, PRAKARI_ACTOR],
    );
    for (id, name) in [
        (EXTRACTION_TYPE, "Surgical extraction"),
        (CROWN_TYPE, "Crown"),
        (EXAM_TYPE, "Exam"),
    ] {
        execute(
            &db,
            "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, ?3, '#336699')",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    let (patient_id, _) = new_patient(&db, "capability", "Ada", "Lovelace");
    let chart_id = office_chart(&db, &patient_id);
    for (id, type_id) in [
        (SURGERY_VISIT, Some(EXTRACTION_TYPE)),
        (CROWN_VISIT, Some(CROWN_TYPE)),
        (EXAM_VISIT, Some(EXAM_TYPE)),
        (UNTYPED_VISIT, None),
    ] {
        execute(
            &db,
            "INSERT INTO appointment \
             (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
              start_utc_offset, end_utc_offset, appointment_type_id) \
             VALUES (?1, ?2, ?3, '2026-06-15T09:00:00', '2026-06-15T10:00:00', 'America/Denver', \
                     '2025b', '-06:00', '-06:00', ?4)",
            rusqlite::params![id, chart_id, PRAKARI_OFFICE, type_id],
        );
    }
    db
}

fn allow(db: &Db, appointment_type_id: &str, operatory_id: &str) {
    execute(
        db,
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, ?2)",
        [appointment_type_id, operatory_id],
    );
}

fn reserve_chair(
    db: &Db,
    appointment_id: Option<&str>,
    operatory_id: &str,
    double_booked: i64,
) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO resource_reservation \
         (appointment_id, office_id, role, operatory_id, starts_at, ends_at, created_command_id, double_booked) \
         VALUES (?1, ?2, 'operatory', ?3, '2026-06-15T15:00:00.000Z', '2026-06-15T16:00:00.000Z', ?4, ?5)",
        rusqlite::params![appointment_id, PRAKARI_OFFICE, operatory_id, COMMAND, double_booked],
    )
}

fn refused_as_not_capable(outcome: rusqlite::Result<usize>) -> bool {
    matches!(outcome, Err(rusqlite::Error::SqliteFailure(_, Some(message))) if message == NOT_CAPABLE)
}

fn active_chair_of(db: &Db, appointment_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT operatory_id FROM resource_reservation \
             WHERE appointment_id = ?1 AND released_at IS NULL",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_restricted_type_reserves_only_the_chairs_set_for_it() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    allow(&db, EXTRACTION_TYPE, CHAIR_THREE);
    assert!(refused_as_not_capable(reserve_chair(
        &db,
        Some(SURGERY_VISIT),
        CHAIR_ONE,
        0
    )));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM resource_reservation"), 0);
    reserve_chair(&db, Some(SURGERY_VISIT), CHAIR_TWO, 0).unwrap();
    assert_eq!(active_chair_of(&db, SURGERY_VISIT), CHAIR_TWO);
}

#[test]
fn a_type_with_no_chairs_set_and_an_untyped_visit_take_any_chair() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    reserve_chair(&db, Some(EXAM_VISIT), CHAIR_ONE, 0).unwrap();
    reserve_chair(&db, Some(UNTYPED_VISIT), CHAIR_THREE, 0).unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM resource_reservation"), 2);
}

#[test]
fn another_types_chair_rows_inserted_first_do_not_open_a_chair_to_a_restricted_type() {
    let db = clinic();
    allow(&db, CROWN_TYPE, CHAIR_ONE);
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    assert!(refused_as_not_capable(reserve_chair(
        &db,
        Some(SURGERY_VISIT),
        CHAIR_ONE,
        0
    )));
    assert!(refused_as_not_capable(reserve_chair(
        &db,
        Some(CROWN_VISIT),
        CHAIR_TWO,
        0
    )));
    reserve_chair(&db, Some(EXAM_VISIT), CHAIR_ONE, 0).unwrap();
}

#[test]
fn moving_an_active_reservation_into_an_incapable_chair_is_refused() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    reserve_chair(&db, Some(SURGERY_VISIT), CHAIR_TWO, 0).unwrap();
    let moved = db.conn().execute(
        "UPDATE resource_reservation SET operatory_id = ?1 WHERE appointment_id = ?2",
        [CHAIR_ONE, SURGERY_VISIT],
    );
    assert!(refused_as_not_capable(moved));
    assert_eq!(active_chair_of(&db, SURGERY_VISIT), CHAIR_TWO);
    allow(&db, EXTRACTION_TYPE, CHAIR_THREE);
    db.conn()
        .execute(
            "UPDATE resource_reservation SET operatory_id = ?1 WHERE appointment_id = ?2",
            [CHAIR_THREE, SURGERY_VISIT],
        )
        .unwrap();
    assert_eq!(active_chair_of(&db, SURGERY_VISIT), CHAIR_THREE);
}

#[test]
fn attaching_a_chair_reservation_to_a_restricted_visit_is_refused_by_update() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    reserve_chair(&db, None, CHAIR_ONE, 0).unwrap();
    let attached = db.conn().execute(
        "UPDATE resource_reservation SET appointment_id = ?1 WHERE appointment_id IS NULL",
        [SURGERY_VISIT],
    );
    assert!(refused_as_not_capable(attached));
}

#[test]
fn releasing_a_reservation_in_a_chair_later_made_incapable_is_allowed() {
    let db = clinic();
    reserve_chair(&db, Some(SURGERY_VISIT), CHAIR_ONE, 0).unwrap();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    let released = db
        .conn()
        .execute(
            "UPDATE resource_reservation SET released_at = '2026-06-15T01:00:00.000Z', released_command_id = ?1 \
             WHERE appointment_id = ?2",
            [COMMAND, SURGERY_VISIT],
        )
        .unwrap();
    assert_eq!(released, 1);
}

#[test]
fn restoring_a_released_reservation_into_a_chair_made_incapable_is_refused() {
    let db = clinic();
    reserve_chair(&db, Some(SURGERY_VISIT), CHAIR_ONE, 0).unwrap();
    db.conn()
        .execute(
            "UPDATE resource_reservation SET released_at = '2026-06-15T01:00:00.000Z', released_command_id = ?1 \
             WHERE appointment_id = ?2",
            [COMMAND, SURGERY_VISIT],
        )
        .unwrap();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    let restored = db.conn().execute(
        "INSERT INTO resource_reservation \
         (appointment_id, office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         SELECT appointment_id, office_id, role, operatory_id, starts_at, ends_at, created_command_id \
         FROM resource_reservation WHERE appointment_id = ?1 AND released_command_id = ?2",
        [SURGERY_VISIT, COMMAND],
    );
    assert!(refused_as_not_capable(restored));
}

#[test]
fn a_chair_reservation_with_no_appointment_is_taken_in_any_chair() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    reserve_chair(&db, None, CHAIR_ONE, 0).unwrap();
    reserve_chair(&db, None, CHAIR_THREE, 0).unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM resource_reservation"), 2);
}

#[test]
fn a_double_booked_chair_row_is_still_checked_for_the_chair_set() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    reserve_chair(&db, Some(EXAM_VISIT), CHAIR_ONE, 0).unwrap();
    assert!(refused_as_not_capable(reserve_chair(
        &db,
        Some(SURGERY_VISIT),
        CHAIR_ONE,
        1
    )));
    reserve_chair(&db, Some(EXAM_VISIT), CHAIR_TWO, 0).unwrap();
    reserve_chair(&db, Some(SURGERY_VISIT), CHAIR_TWO, 1).unwrap();
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM resource_reservation WHERE double_booked = 1"
        ),
        1
    );
}

#[test]
fn a_chair_can_be_set_for_a_type_once_and_only_a_real_type_and_chair() {
    let db = clinic();
    allow(&db, EXTRACTION_TYPE, CHAIR_TWO);
    let again = db.conn().execute(
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, ?2)",
        [EXTRACTION_TYPE, CHAIR_TWO],
    );
    assert!(again.is_err());
    let no_type = db.conn().execute(
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES ('missing', ?1)",
        [CHAIR_ONE],
    );
    assert!(no_type.is_err());
    let no_chair = db.conn().execute(
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, 'missing')",
        [EXTRACTION_TYPE],
    );
    assert!(no_chair.is_err());
}

#[test]
fn the_chair_foreign_key_of_the_capability_table_has_an_index() {
    let db = clinic();
    let columns: Vec<String> = db
        .conn()
        .prepare(
            "SELECT info.name FROM pragma_index_list('appointment_type_operatory') list \
             JOIN pragma_index_info(list.name) info \
             WHERE list.name = 'appointment_type_operatory_operatory' ORDER BY info.seqno",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, ["operatory_id"]);
}
