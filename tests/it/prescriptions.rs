use crate::common::*;
use chrono::{Months, TimeZone, Utc};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::history::{self, AllergyAction, EntryDetails, HistoryAction};
use prakari::permissions::Permission;
use prakari::prescribing::{DeaSchedule, PregnancyCategory};
use prakari::prescriptions::{self, NewPrescription, PrescriptionError};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};

const ASSISTANT: &str = "01JA0000000000000000000910";
const SIGN_ONLY: &str = "01JA0000000000000000000911";
const NO_PERMS: &str = "01JA0000000000000000000912";
const OFFICE_MANAGER: &str = "01JA0000000000000000000913";
const REPORT_ONLY: &str = "01JA0000000000000000000914";
const CHICAGO_MANAGER: &str = "01JA0000000000000000000915";
const OTHER_PATIENT: &str = "01JA0000000000000000000920";
const OTHER_PERSON: &str = "01JA0000000000000000000921";
const OTHER_CHART: &str = "01JA0000000000000000000922";
const MISSING_CHART: &str = "01JA00000000000000000099ZZ";

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn record_allergy(books: &Books, key: &str, allergen: &str, reaction: Option<&str>) -> String {
    history::record_allergy(
        &books.db,
        &request(key, "hash"),
        &AllergyAction::Entry(HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: allergen,
                detail: reaction,
                source: None,
            },
        }),
    )
    .unwrap()
}

fn record_pregnancy(books: &Books, key: &str, detail: Option<&str>) -> String {
    history::record_risk_flag(
        &books.db,
        &request(key, "hash"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "pregnancy",
                detail,
                source: None,
            },
        },
    )
    .unwrap()
}

fn base_rx<'a>(chart_id: &'a str, drug_name: &'a str) -> NewPrescription<'a> {
    NewPrescription {
        chart_id,
        prescriber_provider_id: Some(PRAKARI_PROVIDER),
        office_id: Some(PRAKARI_OFFICE),
        drug_name,
        strength: "500 mg",
        directions: "Take 1 capsule by mouth three times daily for 7 days",
        quantity: "21 capsules",
        refills: 0,
        dea_schedule: None,
        pregnancy_category: None,
        allergy_override_reason: None,
        pregnancy_warning_acknowledged: false,
    }
}

fn index_columns(db: &prakari::db::Db, index_name: &str) -> Vec<String> {
    db.conn()
        .prepare(&format!(
            "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn text_cell(cell: &Cell) -> &str {
    match cell {
        Cell::Text(value) => value.as_str(),
        other => panic!("expected text cell, got {other:?}"),
    }
}

#[test]
fn prescription_and_annotation_tables_index_every_foreign_key() {
    let books = books();
    let expected: &[(&str, &[&str])] = &[
        ("prescription_chart", &["chart_id"]),
        ("prescription_patient", &["patient_id"]),
        ("prescription_office", &["office_id"]),
        ("prescription_prescriber", &["prescriber_provider_id"]),
        ("prescription_user", &["prescribed_by_user_id"]),
        ("prescription_command", &["command_id"]),
        ("prescription_written_on", &["written_on"]),
        ("prescription_annotation_prescription", &["prescription_id"]),
        ("prescription_annotation_user", &["annotated_by_user_id"]),
        ("prescription_annotation_command", &["command_id"]),
    ];
    for (index, columns) in expected {
        let actual = index_columns(&books.db, index);
        let wanted: Vec<String> = columns.iter().map(|col| (*col).to_string()).collect();
        assert_eq!(actual, wanted, "{index}");
    }
}

#[test]
fn prescription_and_annotation_triggers_forbid_update_and_delete_after_insert() {
    let books = books();
    let rx = prescriptions::write_prescription(
        &books.db,
        &request("rx-immut", "hash"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    )
    .unwrap();
    let annotation = prescriptions::annotate_prescription(
        &books.db,
        &request("ann-immut", "hash"),
        &books.chart_id,
        &rx.id,
        "Pharmacy confirmed receipt",
    )
    .unwrap();

    let rx_update = books
        .db
        .conn()
        .execute(
            "UPDATE prescription SET quantity = '30 capsules' WHERE id = ?1",
            [&rx.id],
        )
        .unwrap_err();
    assert!(
        rx_update
            .to_string()
            .contains("prescription is immutable after transmission; add an annotation instead"),
        "{rx_update}"
    );

    let rx_delete = books
        .db
        .conn()
        .execute("DELETE FROM prescription WHERE id = ?1", [&rx.id])
        .unwrap_err();
    assert!(
        rx_delete
            .to_string()
            .contains("prescription is immutable after transmission; add an annotation instead"),
        "{rx_delete}"
    );

    let ann_update = books
        .db
        .conn()
        .execute(
            "UPDATE prescription_annotation SET note = 'Altered' WHERE id = ?1",
            [&annotation.id],
        )
        .unwrap_err();
    assert!(
        ann_update
            .to_string()
            .contains("prescription annotation is immutable"),
        "{ann_update}"
    );

    let ann_delete = books
        .db
        .conn()
        .execute(
            "DELETE FROM prescription_annotation WHERE id = ?1",
            [&annotation.id],
        )
        .unwrap_err();
    assert!(
        ann_delete
            .to_string()
            .contains("prescription annotation is immutable"),
        "{ann_delete}"
    );
}

#[test]
fn prescription_schema_check_constraints_reject_each_invalid_value() {
    let books = books();
    let valid_rx = prescriptions::write_prescription(
        &books.db,
        &request("seed-cmd", "hash"),
        &base_rx(&books.chart_id, "Acetaminophen"),
    )
    .unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM prescription WHERE id = ?1",
            [&valid_rx.id],
            |row| row.get(0),
        )
        .unwrap();

    let insert_sql = "INSERT INTO prescription ( \
        id, position, chart_id, patient_id, office_id, prescriber_provider_id, \
        prescribed_by_user_id, drug_name, strength, directions, quantity, refills, \
        dea_schedule, pregnancy_category, status, written_on, signed_at, \
        allergy_override_allergen, allergy_override_reaction, allergy_override_reason, \
        pregnancy_warning_acknowledged, pregnancy_warning_text, command_id \
    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)";

    type CheckCase<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        i64,
        Option<&'a str>,
        Option<&'a str>,
        &'a str,
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        i64,
        Option<&'a str>,
    );

    let cases: Vec<CheckCase<'_>> = vec![
        (
            "   ",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "  ",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "  ",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "  ",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            -1,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            Some("I"),
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            Some("Z"),
            "transmitted",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "draft",
            "2026-11-24",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-2",
            None,
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            Some("Penicillin"),
            None,
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            Some("Reason"),
            0,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            1,
            None,
        ),
        (
            "Drug",
            "500 mg",
            "Take 1",
            "10",
            0,
            None,
            None,
            "transmitted",
            "2026-11-24",
            None,
            None,
            1,
            Some("   "),
        ),
    ];

    for (idx, case) in cases.iter().enumerate() {
        let id = format!("01JB00000000000000000000{:02}", idx);
        let pos = (idx + 10) as i64;
        let result = books.db.conn().execute(
            insert_sql,
            rusqlite::params![
                id,
                pos,
                books.chart_id,
                books.patient_id,
                PRAKARI_OFFICE,
                PRAKARI_PROVIDER,
                PRAKARI_ACTOR,
                case.0,
                case.1,
                case.2,
                case.3,
                case.4,
                case.5,
                case.6,
                case.7,
                case.8,
                "2026-11-24T17:00:00.000Z",
                case.9,
                Option::<&str>::None,
                case.10,
                case.11,
                case.12,
                command_id,
            ],
        );
        assert!(result.is_err(), "case {idx} should fail CHECK constraint");
    }

    let blank_ann = books.db.conn().execute(
        "INSERT INTO prescription_annotation \
         (id, prescription_id, position, note, annotated_by_user_id, annotated_at, command_id) \
         VALUES ('01JB0000000000000000000099', ?1, 99, '   ', ?2, '2026-11-24T17:00:00.000Z', ?3)",
        rusqlite::params![valid_rx.id, PRAKARI_ACTOR, command_id],
    );
    assert!(blank_ann.is_err());
}

#[test]
fn penicillin_anaphylaxis_blocks_amoxicillin_naming_allergy_and_reaction_until_overridden_with_stored_reason()
 {
    let books = books();
    record_allergy(&books, "allergy-pen", "Penicillin", Some("Anaphylaxis"));

    let safety = prescriptions::check_safety(
        &books.db,
        &READER,
        &books.chart_id,
        "Amoxicillin",
        None,
        None,
    )
    .unwrap();
    assert!(safety.requires_allergy_override);
    assert_eq!(safety.allergy_alerts.len(), 1);
    assert_eq!(safety.allergy_alerts[0].allergen, "Penicillin");
    assert_eq!(
        safety.allergy_alerts[0].reaction.as_deref(),
        Some("Anaphylaxis")
    );
    assert!(safety.allergy_alerts[0].message.contains("Penicillin"));
    assert!(safety.allergy_alerts[0].message.contains("Anaphylaxis"));

    let blocked = prescriptions::write_prescription(
        &books.db,
        &request("rx-blocked", "hash"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    );
    match blocked {
        Err(CommandError::Prescription(PrescriptionError::AllergyConflict { alerts })) => {
            assert_eq!(alerts.len(), 1);
            assert_eq!(alerts[0].allergen, "Penicillin");
            assert_eq!(alerts[0].reaction.as_deref(), Some("Anaphylaxis"));
            assert!(alerts[0].message.contains("Penicillin"));
            assert!(alerts[0].message.contains("Anaphylaxis"));
        }
        other => panic!("expected AllergyConflict, got {other:?}"),
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM prescription"), 0);

    let blank_reason = prescriptions::write_prescription(
        &books.db,
        &request("rx-blank-reason", "hash"),
        &NewPrescription {
            allergy_override_reason: Some("   "),
            ..base_rx(&books.chart_id, "Amoxicillin")
        },
    );
    assert!(matches!(
        blank_reason,
        Err(CommandError::Prescription(
            PrescriptionError::AllergyConflict { .. }
        ))
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM prescription"), 0);

    let override_reason = "Allergist skin test negative; cleared for oral beta-lactams";
    let overridden = prescriptions::write_prescription(
        &books.db,
        &request("rx-override", "hash"),
        &NewPrescription {
            allergy_override_reason: Some(override_reason),
            ..base_rx(&books.chart_id, "Amoxicillin")
        },
    )
    .unwrap();
    assert_eq!(
        overridden.allergy_override_allergen.as_deref(),
        Some("Penicillin")
    );
    assert_eq!(
        overridden.allergy_override_reaction.as_deref(),
        Some("Anaphylaxis")
    );
    assert_eq!(
        overridden.allergy_override_reason.as_deref(),
        Some(override_reason)
    );

    let listed = prescriptions::list_prescriptions(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].allergy_override_reason.as_deref(),
        Some(override_reason)
    );

    let audit_actions: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT action FROM audit_event \
             WHERE outcome = 'success' AND target_table = 'prescription' AND target_id = ?1 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([&overridden.id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        audit_actions,
        vec![
            "write_prescription".to_string(),
            "override_allergy_prescription".to_string(),
        ]
    );
}

#[test]
fn inactive_allergy_does_not_block_prescribing_and_cross_reactivity_covers_clinical_classes() {
    let books = books();
    let pen_id = record_allergy(&books, "allergy-pen-end", "Penicillin", Some("Hives"));
    history::record_allergy(
        &books.db,
        &request("inactivate-pen", "hash"),
        &AllergyAction::Entry(HistoryAction::Inactivated {
            id: &pen_id,
            reason: "Cleared by allergist",
        }),
    )
    .unwrap();
    let clear = prescriptions::check_safety(
        &books.db,
        &READER,
        &books.chart_id,
        "Amoxicillin",
        None,
        None,
    )
    .unwrap();
    assert!(!clear.requires_allergy_override);
    assert!(clear.allergy_alerts.is_empty());

    let pairs = [
        ("Aspirin", "Asthma attack", "Ibuprofen"),
        ("Sulfa", "Stevens-Johnson rash", "Bactrim"),
        ("Erythromycin", "Severe hives", "Azithromycin"),
        ("Codeine", "Angioedema", "Hydrocodone/Acetaminophen"),
        ("Lidocaine", "Syncope", "Articaine"),
        ("Clindamycin", "Rash", "Clindamycin"),
    ];
    for (idx, (allergen, reaction, drug)) in pairs.iter().enumerate() {
        let fresh = books_with_allergies(allergen, reaction);
        let check =
            prescriptions::check_safety(&fresh.db, &READER, &fresh.chart_id, drug, None, None)
                .unwrap();
        assert!(
            check.requires_allergy_override,
            "pair {idx}: {allergen} should flag {drug}"
        );
        assert_eq!(check.allergy_alerts[0].allergen, *allergen);
        assert_eq!(check.allergy_alerts[0].reaction.as_deref(), Some(*reaction));
    }
}

fn books_with_allergies(allergen: &str, reaction: &str) -> Books {
    let books = books();
    record_allergy(&books, "seed-allergy", allergen, Some(reaction));
    books
}

#[test]
fn pregnant_patient_receives_category_d_and_x_warnings_and_unacknowledged_order_is_refused() {
    let books = books();
    let not_pregnant = prescriptions::check_safety(
        &books.db,
        &READER,
        &books.chart_id,
        "Doxycycline",
        None,
        None,
    )
    .unwrap();
    assert_eq!(not_pregnant.pregnancy_category, Some(PregnancyCategory::D));
    assert!(!not_pregnant.requires_pregnancy_acknowledgment);
    assert!(not_pregnant.pregnancy_warning.is_none());

    record_pregnancy(&books, "preg-flag", Some("24 weeks"));

    let doxy = prescriptions::check_safety(
        &books.db,
        &READER,
        &books.chart_id,
        "Doxycycline",
        None,
        None,
    )
    .unwrap();
    assert_eq!(doxy.pregnancy_category, Some(PregnancyCategory::D));
    assert!(doxy.requires_pregnancy_acknowledgment);
    let warning = doxy.pregnancy_warning.as_ref().unwrap();
    assert_eq!(warning.category, PregnancyCategory::D);
    assert!(warning.message.contains("Category D"));

    let triazolam =
        prescriptions::check_safety(&books.db, &READER, &books.chart_id, "Triazolam", None, None)
            .unwrap();
    assert_eq!(triazolam.pregnancy_category, Some(PregnancyCategory::X));
    assert!(triazolam.requires_pregnancy_acknowledgment);
    assert_eq!(triazolam.dea_schedule, Some(DeaSchedule::IV));

    let safe = prescriptions::check_safety(
        &books.db,
        &READER,
        &books.chart_id,
        "Amoxicillin",
        None,
        None,
    )
    .unwrap();
    assert_eq!(safe.pregnancy_category, Some(PregnancyCategory::B));
    assert!(!safe.requires_pregnancy_acknowledgment);
    assert!(safe.pregnancy_warning.is_none());

    let refused = prescriptions::write_prescription(
        &books.db,
        &request("rx-preg-unack", "hash"),
        &NewPrescription {
            strength: "100 mg",
            directions: "Take 1 capsule twice daily for 7 days",
            quantity: "14 capsules",
            ..base_rx(&books.chart_id, "Doxycycline")
        },
    );
    match refused {
        Err(CommandError::Prescription(PrescriptionError::PregnancyRiskUnacknowledged {
            warning,
        })) => {
            assert_eq!(warning.category, PregnancyCategory::D);
            assert!(warning.message.contains("Category D"));
        }
        other => panic!("expected PregnancyRiskUnacknowledged, got {other:?}"),
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM prescription"), 0);

    let written = prescriptions::write_prescription(
        &books.db,
        &request("rx-preg-ack", "hash"),
        &NewPrescription {
            strength: "100 mg",
            directions: "Take 1 capsule twice daily for 7 days",
            quantity: "14 capsules",
            pregnancy_warning_acknowledged: true,
            ..base_rx(&books.chart_id, "Doxycycline")
        },
    )
    .unwrap();
    assert_eq!(written.pregnancy_category, Some(PregnancyCategory::D));
    assert!(written.pregnancy_warning_acknowledged);
    assert!(
        written
            .pregnancy_warning_text
            .as_deref()
            .unwrap()
            .contains("Category D")
    );
}

#[test]
fn allergy_conflict_is_checked_before_pregnancy_risk_when_both_apply() {
    let books = books();
    record_allergy(&books, "allergy-nsaid", "NSAID", Some("Hives"));
    record_pregnancy(&books, "preg-both", Some("26 weeks"));

    let first = prescriptions::write_prescription(
        &books.db,
        &request("both-1", "hash"),
        &base_rx(&books.chart_id, "Ibuprofen"),
    );
    assert!(matches!(
        first,
        Err(CommandError::Prescription(
            PrescriptionError::AllergyConflict { .. }
        ))
    ));

    let second = prescriptions::write_prescription(
        &books.db,
        &request("both-2", "hash"),
        &NewPrescription {
            allergy_override_reason: Some("Short course cleared by OB"),
            ..base_rx(&books.chart_id, "Ibuprofen")
        },
    );
    assert!(matches!(
        second,
        Err(CommandError::Prescription(
            PrescriptionError::PregnancyRiskUnacknowledged { .. }
        ))
    ));

    let third = prescriptions::write_prescription(
        &books.db,
        &request("both-3", "hash"),
        &NewPrescription {
            allergy_override_reason: Some("Short course cleared by OB"),
            pregnancy_warning_acknowledged: true,
            ..base_rx(&books.chart_id, "Ibuprofen")
        },
    )
    .unwrap();
    assert_eq!(third.allergy_override_allergen.as_deref(), Some("NSAID"));
    assert!(third.pregnancy_warning_acknowledged);
}

#[test]
fn writing_a_prescription_requires_both_note_sign_and_chart_record_before_lookup() {
    let books = books();
    insert_user_with_template(&books.db, ASSISTANT, "Dental Assistant", "ast");
    insert_user(&books.db, SIGN_ONLY, "Sign Only");
    create_role(&books.db, "sign-only", "Sign Only", &[Permission::NoteSign]);
    assign_role(&books.db, SIGN_ONLY, "sign-only", None);
    insert_user(&books.db, NO_PERMS, "No Perms");

    let assistant_attempt = prescriptions::write_prescription(
        &books.db,
        &as_user(ASSISTANT, "ast-rx"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    );
    assert!(matches!(
        assistant_attempt,
        Err(CommandError::Forbidden {
            permission: Permission::NoteSign
        })
    ));

    let sign_only_attempt = prescriptions::write_prescription(
        &books.db,
        &as_user(SIGN_ONLY, "sign-rx"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    );
    assert!(matches!(
        sign_only_attempt,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));

    let missing_chart_attempt = prescriptions::write_prescription(
        &books.db,
        &as_user(NO_PERMS, "none-rx"),
        &base_rx(MISSING_CHART, "Amoxicillin"),
    );
    assert!(matches!(
        missing_chart_attempt,
        Err(CommandError::Forbidden {
            permission: Permission::NoteSign
        })
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM prescription"), 0);
}

#[test]
fn prescribing_report_shows_fourteen_month_old_prescription_flags_controlled_substances_and_shows_annotations()
 {
    let books = books();
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    let now = books.db.now_utc();
    let fourteen_months_ago = now.date().checked_sub_months(Months::new(14)).unwrap();
    let past_instant = Utc
        .from_utc_datetime(&fourteen_months_ago.and_hms_opt(17, 0, 0).unwrap())
        .fixed_offset();

    let controlled = books
        .db
        .at_instant(past_instant, |db| {
            prescriptions::write_prescription(
                db,
                &request("rx-14m-controlled", "hash"),
                &NewPrescription {
                    drug_name: "Hydrocodone/Acetaminophen",
                    strength: "5-325 mg",
                    directions: "Take 1 tablet every 6 hours as needed for severe pain",
                    quantity: "12 tablets",
                    refills: 0,
                    ..base_rx(&books.chart_id, "Hydrocodone/Acetaminophen")
                },
            )
        })
        .unwrap();
    assert_eq!(controlled.dea_schedule, Some(DeaSchedule::II));
    assert_eq!(controlled.written_on, fourteen_months_ago);

    let non_controlled = prescriptions::write_prescription(
        &books.db,
        &request("rx-today-amox", "hash"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    )
    .unwrap();
    assert_eq!(non_controlled.dea_schedule, None);

    prescriptions::annotate_prescription(
        &books.db,
        &request("ann-1", "hash"),
        &books.chart_id,
        &controlled.id,
        "PDMP verified prior to dispensing",
    )
    .unwrap();

    let manager = Reader {
        user_id: OFFICE_MANAGER,
    };
    let report = catalog::run_report(
        &books.db,
        &manager,
        "prescriptions",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(report.rows.len(), 2);

    let today_row = &report.rows[0];
    assert_eq!(today_row.key, non_controlled.id);
    assert_eq!(text_cell(&today_row.cells[1]), "Dr. Grace");
    assert_eq!(text_cell(&today_row.cells[2]), "Ada Lovelace");
    assert_eq!(text_cell(&today_row.cells[3]), "Amoxicillin 500 mg");
    assert_eq!(text_cell(&today_row.cells[4]), "21 capsules");
    assert_eq!(text_cell(&today_row.cells[5]), "No");

    let old_row = &report.rows[1];
    assert_eq!(old_row.key, controlled.id);
    assert_eq!(
        text_cell(&old_row.cells[0]),
        fourteen_months_ago.format("%Y-%m-%d").to_string()
    );
    assert_eq!(text_cell(&old_row.cells[1]), "Dr. Grace");
    assert_eq!(text_cell(&old_row.cells[2]), "Ada Lovelace");
    assert_eq!(
        text_cell(&old_row.cells[3]),
        "Hydrocodone/Acetaminophen 5-325 mg"
    );
    assert_eq!(text_cell(&old_row.cells[4]), "12 tablets");
    assert_eq!(text_cell(&old_row.cells[5]), "Review — Schedule II");
    assert_eq!(
        text_cell(&old_row.cells[7]),
        "1: PDMP verified prior to dispensing"
    );

    let patient_audits: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'prescriptions' \
               AND target_table = 'prescription' AND patient_id = ?2",
            rusqlite::params![OFFICE_MANAGER, books.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(patient_audits, 1);

    let filtered = catalog::run_report(
        &books.db,
        &manager,
        "prescriptions",
        &ReportRequest {
            from: Some(fourteen_months_ago),
            to: Some(fourteen_months_ago),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].key, controlled.id);
}

#[test]
fn prescribing_report_scopes_by_office_and_withholds_patient_name_without_patient_view() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Chicago', 'Patient')",
        [OTHER_PERSON],
    );
    execute(
        &books.db,
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        [
            OTHER_PATIENT,
            OTHER_PERSON,
            PRAKARI_PRACTICE,
            PRAKARI_CHICAGO_OFFICE,
        ],
    );
    execute(
        &books.db,
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', 'other-chart')",
        [OTHER_CHART, OTHER_PATIENT],
    );

    prescriptions::write_prescription(
        &books.db,
        &request("rx-denver", "hash"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    )
    .unwrap();
    prescriptions::write_prescription(
        &books.db,
        &request("rx-chicago", "hash"),
        &NewPrescription {
            office_id: Some(PRAKARI_CHICAGO_OFFICE),
            ..base_rx(OTHER_CHART, "Azithromycin")
        },
    )
    .unwrap();

    insert_user(&books.db, CHICAGO_MANAGER, "Chicago Manager");
    create_role(
        &books.db,
        "chi-om",
        "Chicago OM",
        &[Permission::ReportProduction, Permission::PatientView],
    );
    assign_role(
        &books.db,
        CHICAGO_MANAGER,
        "chi-om",
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    let chicago_report = catalog::run_report(
        &books.db,
        &Reader {
            user_id: CHICAGO_MANAGER,
        },
        "prescriptions",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(chicago_report.rows.len(), 1);
    assert_eq!(
        text_cell(&chicago_report.rows[0].cells[2]),
        "Chicago Patient"
    );
    assert_eq!(
        text_cell(&chicago_report.rows[0].cells[3]),
        "Azithromycin 500 mg"
    );

    insert_user(&books.db, REPORT_ONLY, "Report Only");
    create_role(
        &books.db,
        "report-only",
        "Report Only",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, REPORT_ONLY, "report-only", None);

    let withheld_report = catalog::run_report(
        &books.db,
        &Reader {
            user_id: REPORT_ONLY,
        },
        "prescriptions",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(withheld_report.rows.len(), 2);
    assert_eq!(text_cell(&withheld_report.rows[0].cells[2]), "Withheld");
    assert_eq!(text_cell(&withheld_report.rows[1].cells[2]), "Withheld");
}

#[test]
fn annotating_a_prescription_refuses_blank_note_and_other_chart_and_preserves_order() {
    let books = books();
    let rx = prescriptions::write_prescription(
        &books.db,
        &request("rx-ann", "hash"),
        &base_rx(&books.chart_id, "Amoxicillin"),
    )
    .unwrap();

    let blank = prescriptions::annotate_prescription(
        &books.db,
        &request("ann-blank", "hash"),
        &books.chart_id,
        &rx.id,
        "   ",
    );
    assert!(matches!(
        blank,
        Err(CommandError::Prescription(
            PrescriptionError::EmptyAnnotation
        ))
    ));

    let wrong_chart = prescriptions::annotate_prescription(
        &books.db,
        &request("ann-wrong-chart", "hash"),
        MISSING_CHART,
        &rx.id,
        "Wrong chart",
    );
    assert!(matches!(
        wrong_chart,
        Err(CommandError::Prescription(
            PrescriptionError::UnknownPrescription
        ))
    ));

    prescriptions::annotate_prescription(
        &books.db,
        &request("ann-first", "hash"),
        &books.chart_id,
        &rx.id,
        "First note",
    )
    .unwrap();
    prescriptions::annotate_prescription(
        &books.db,
        &request("ann-second", "hash"),
        &books.chart_id,
        &rx.id,
        "Second note",
    )
    .unwrap();

    let listed = prescriptions::list_prescriptions(&books.db, &READER, &books.chart_id).unwrap();
    let notes: Vec<&str> = listed[0]
        .annotations
        .iter()
        .map(|ann| ann.note.as_str())
        .collect();
    assert_eq!(notes, vec!["First note", "Second note"]);
}
