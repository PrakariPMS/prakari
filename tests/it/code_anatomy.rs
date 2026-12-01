use crate::common::*;
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::code_anatomy::{CodeAnatomyWarning, TreatmentArea};
use prakari::commands::CommandError;
use prakari::plans::{
    self, PlanItemWarning, PlanTarget, PlanVersion, PlanWarning, PlannedItem, SavedPlanVersion,
};

const ANATOMY_CODE: &str = "01JA0000000000000000000171";

fn code_with(books: &Books, area: Option<&str>, surface_count: Option<i64>) {
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count) \
         VALUES (?1, ?2, 'T9001', ?3, ?4)",
        rusqlite::params![ANATOMY_CODE, PRAKARI_PRACTICE, area, surface_count],
    );
    insert_code_editions(&books.db, ANATOMY_CODE, "T9001");
}

fn tooth(surfaces: Option<&'static str>) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some("14"),
        surfaces,
        region_kind: None,
        region: None,
    }
}

fn quadrant() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some("upper_right"),
    }
}

fn arch() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("arch"),
        region: Some("upper"),
    }
}

fn complete(
    books: &Books,
    key: &str,
    target: AnatomicalTargetInput,
) -> Result<clinical::ProcedureCompletion, CommandError> {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: ANATOMY_CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target,
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
}

fn warnings_on_completion(
    area: Option<&str>,
    surface_count: Option<i64>,
    target: AnatomicalTargetInput,
) -> Vec<CodeAnatomyWarning> {
    let books = books();
    code_with(&books, area, surface_count);
    complete(&books, "complete", target).unwrap().warnings
}

fn save_item(
    books: &Books,
    key: &str,
    target: Option<AnatomicalTargetInput>,
) -> Result<SavedPlanVersion, CommandError> {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: None,
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: ANATOMY_CODE,
                    phase: 1,
                    target,
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
}

#[test]
fn a_region_target_on_a_tooth_code_warns_and_the_procedure_is_still_completed() {
    let books = books();
    code_with(&books, Some("tooth"), None);
    let completion = complete(&books, "complete", quadrant()).unwrap();
    assert_eq!(
        completion.warnings,
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::Tooth
        }]
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM anatomical_target"),
        1
    );
}

#[test]
fn a_tooth_target_on_a_quadrant_code_warns() {
    assert_eq!(
        warnings_on_completion(Some("quadrant"), None, tooth(None)),
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::Quadrant
        }]
    );
}

#[test]
fn each_region_treatment_area_rejects_the_other_region_kinds() {
    assert_eq!(
        warnings_on_completion(Some("arch"), None, quadrant()),
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::Arch
        }]
    );
    assert_eq!(
        warnings_on_completion(Some("sextant"), None, arch()),
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::Sextant
        }]
    );
    assert_eq!(
        warnings_on_completion(Some("mouth"), None, arch()),
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::Mouth
        }]
    );
}

#[test]
fn a_none_treatment_area_accepts_whole_mouth_and_warns_for_a_tooth() {
    assert_eq!(
        warnings_on_completion(Some("none"), None, whole_mouth()),
        []
    );
    assert_eq!(
        warnings_on_completion(Some("none"), None, tooth(None)),
        [CodeAnatomyWarning::TargetNotForTreatmentArea {
            treatment_area: TreatmentArea::None
        }]
    );
}

#[test]
fn a_code_without_a_treatment_area_is_never_checked_for_target_or_surfaces() {
    for target in [tooth(None), tooth(Some("MOD")), quadrant(), whole_mouth()] {
        assert_eq!(warnings_on_completion(None, None, target), []);
    }
}

#[test]
fn a_target_that_matches_the_treatment_area_does_not_warn() {
    assert_eq!(warnings_on_completion(Some("tooth"), None, tooth(None)), []);
    assert_eq!(
        warnings_on_completion(Some("tooth_range"), None, tooth(None)),
        []
    );
    assert_eq!(
        warnings_on_completion(Some("quadrant"), None, quadrant()),
        []
    );
    assert_eq!(warnings_on_completion(Some("arch"), None, arch()), []);
    assert_eq!(
        warnings_on_completion(Some("mouth"), None, whole_mouth()),
        []
    );
    assert_eq!(
        warnings_on_completion(Some("surface"), Some(3), tooth(Some("MOD"))),
        []
    );
}

#[test]
fn a_surface_code_without_surfaces_warns() {
    assert_eq!(
        warnings_on_completion(Some("surface"), None, tooth(None)),
        [CodeAnatomyWarning::SurfacesMissing]
    );
}

#[test]
fn a_surface_code_without_surfaces_does_not_also_warn_about_the_count() {
    assert_eq!(
        warnings_on_completion(Some("surface"), Some(2), tooth(None)),
        [CodeAnatomyWarning::SurfacesMissing]
    );
}

#[test]
fn a_non_surface_code_with_surfaces_warns() {
    assert_eq!(
        warnings_on_completion(Some("tooth"), None, tooth(Some("O"))),
        [CodeAnatomyWarning::SurfacesNotExpected]
    );
}

#[test]
fn a_surface_count_that_differs_from_the_code_warns_with_both_numbers() {
    assert_eq!(
        warnings_on_completion(Some("surface"), Some(2), tooth(Some("MOD"))),
        [CodeAnatomyWarning::SurfaceCountMismatch {
            expected: 2,
            actual: 3
        }]
    );
}

#[test]
fn a_surface_count_is_checked_even_when_the_code_has_no_treatment_area() {
    assert_eq!(
        warnings_on_completion(None, Some(1), tooth(Some("MO"))),
        [CodeAnatomyWarning::SurfaceCountMismatch {
            expected: 1,
            actual: 2
        }]
    );
}

#[test]
fn a_code_without_a_surface_count_accepts_any_number_of_surfaces() {
    assert_eq!(
        warnings_on_completion(Some("surface"), None, tooth(Some("MODBL"))),
        []
    );
}

#[test]
fn repeated_surface_letters_count_once() {
    assert_eq!(
        warnings_on_completion(Some("surface"), Some(2), tooth(Some("MOOM"))),
        []
    );
}

#[test]
fn surface_letters_are_counted_without_regard_to_case() {
    assert_eq!(
        warnings_on_completion(Some("surface"), Some(1), tooth(Some("Oo"))),
        []
    );
}

#[test]
fn replaying_a_completion_returns_the_warnings_again() {
    let books = books();
    code_with(&books, Some("tooth"), None);
    let first = complete(&books, "same-key", quadrant()).unwrap();
    let second = complete(&books, "same-key", quadrant()).unwrap();
    assert_eq!(first.procedure_id, second.procedure_id);
    assert_eq!(first.warnings, second.warnings);
    assert_eq!(second.warnings.len(), 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 1);
}

#[test]
fn a_plan_item_with_a_mismatched_target_warns_and_the_version_is_still_saved() {
    let books = books();
    code_with(&books, Some("tooth"), None);
    let saved = save_item(&books, "plan", Some(quadrant())).unwrap();
    assert_eq!(
        saved.warnings,
        [PlanItemWarning {
            item_index: 1,
            warning: PlanWarning::CodeAnatomy(CodeAnatomyWarning::TargetNotForTreatmentArea {
                treatment_area: TreatmentArea::Tooth
            })
        }]
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        2
    );
}

#[test]
fn a_plan_item_for_a_tooth_code_without_a_target_warns_that_the_tooth_is_missing() {
    let books = books();
    code_with(&books, Some("tooth"), None);
    let saved = save_item(&books, "plan", None).unwrap();
    assert_eq!(
        saved.warnings,
        [PlanItemWarning {
            item_index: 1,
            warning: PlanWarning::CodeAnatomy(CodeAnatomyWarning::ToothTargetMissing)
        }]
    );
}

#[test]
fn a_surface_plan_item_without_a_target_warns_that_the_tooth_is_missing() {
    let books = books();
    code_with(&books, Some("surface"), Some(2));
    let saved = save_item(&books, "plan", None).unwrap();
    assert_eq!(
        saved.warnings,
        [PlanItemWarning {
            item_index: 1,
            warning: PlanWarning::CodeAnatomy(CodeAnatomyWarning::ToothTargetMissing)
        }]
    );
}

#[test]
fn a_plan_item_with_a_matching_target_does_not_warn() {
    let books = books();
    code_with(&books, Some("surface"), Some(2));
    let saved = save_item(&books, "plan", Some(tooth(Some("DO")))).unwrap();
    assert_eq!(saved.warnings, []);
}

#[test]
fn a_plan_item_surface_count_mismatch_warns() {
    let books = books();
    code_with(&books, Some("surface"), Some(2));
    let saved = save_item(&books, "plan", Some(tooth(Some("D")))).unwrap();
    assert_eq!(
        saved.warnings,
        [PlanItemWarning {
            item_index: 1,
            warning: PlanWarning::CodeAnatomy(CodeAnatomyWarning::SurfaceCountMismatch {
                expected: 2,
                actual: 1
            })
        }]
    );
}

#[test]
fn a_region_code_without_a_target_does_not_warn() {
    let books = books();
    code_with(&books, Some("quadrant"), None);
    assert_eq!(save_item(&books, "plan", None).unwrap().warnings, []);
}

#[test]
fn an_unknown_treatment_area_is_rejected_by_the_schema() {
    let books = books();
    let outcome = books.db.conn().execute(
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area) \
         VALUES (?1, ?2, 'T9002', 'molar')",
        [ANATOMY_CODE, PRAKARI_PRACTICE],
    );
    assert!(outcome.is_err());
}

#[test]
fn a_surface_count_outside_one_to_five_is_rejected_by_the_schema() {
    let books = books();
    for (index, bad) in [0_i64, 6].into_iter().enumerate() {
        let outcome = books.db.conn().execute(
            "INSERT INTO procedurecode (id, practice_id, code, surface_count) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                format!("01JA00000000000000000009{index:02}"),
                PRAKARI_PRACTICE,
                format!("T90{index}"),
                bad
            ],
        );
        assert!(outcome.is_err());
    }
}

#[test]
fn a_new_procedure_code_has_no_treatment_area_and_no_surface_count() {
    let books = books();
    let (area, surface_count): (Option<String>, Option<i64>) = books
        .db
        .conn()
        .query_row(
            "SELECT treatment_area, surface_count FROM procedurecode WHERE id = ?1",
            [CODE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((area, surface_count), (None, None));
}
