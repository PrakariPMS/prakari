use prakari::clinical::{CarryUndoCause, ClinicalError};
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::payloads::CoreCommandPayload;
use prakari::perio::{FilledBand, NoReadingsReason, PerioError, PerioSite};
use prakari::plans;

use super::claims::claim_refusal;
use super::documents::document_refusal;
use super::{ApiError, refusal, zone_failure};

const BUCCAL_BAND: [PerioSite; 3] = [
    PerioSite::DistoBuccal,
    PerioSite::Buccal,
    PerioSite::MesioBuccal,
];
const LINGUAL_BAND: [PerioSite; 3] = [
    PerioSite::DistoLingual,
    PerioSite::Lingual,
    PerioSite::MesioLingual,
];
const BONE_LOSS_OUT_OF_RANGE: &str = "Bone loss is a whole percentage from 0 to 100.";
const CARRIED_DATE_HAS_EXAM: &str =
    "That date already has an exam. Carry forward before the first reading.";
const CARRIED_TODAY_HAS_EXAM: &str =
    "Today already has an exam. Carry forward before the first reading.";
const CARRIED_SOURCE_INVALID: &str =
    "Carry forward from an earlier exam of this chart that is not entered in error.";
const CARRY_UNDO_READINGS: &str = "Readings stand on this exam, so the carry-forward can't be undone. Mark the exam entered in error instead.";
const CARRY_UNDO_REVISED: &str = "This exam was revised after the carry-forward, so it can't be undone. Mark the exam entered in error instead.";
const CARRY_UNDO_STAGED: &str = "This exam was staged after the carry-forward, so it can't be undone. Mark the exam entered in error instead.";
const CARRY_UNDO_FINISHED: &str = "This exam was finished after the carry-forward, so it can't be undone. Mark the exam entered in error instead.";
const EXAM_FINISHED: &str = "This exam is finished. Revise it with a reason.";
const CHANGED_AFTER_RECORDED: &str =
    "That entry was changed after it was recorded, so it cannot be undone.";
const CORRECT_OR_MARK_IN_ERROR: &str = " Correct it or mark it entered in error instead.";

pub(super) fn undo_failure(
    db: &Db,
    command: &CoreCommandPayload,
    failure: CommandError,
) -> ApiError {
    let CoreCommandPayload::Undo {
        undone_command_id, ..
    } = command
    else {
        return chart_command_failure(failure);
    };
    let changed = matches!(
        failure,
        CommandError::Clinical(ClinicalError::StreamChangedAfterCommand)
    );
    let of_a_plan = plans::command_added_plan_version(db, undone_command_id).unwrap_or(false);
    if changed && !of_a_plan {
        return ApiError::Refused {
            code: "stream_changed_after_command",
            message: format!("{CHANGED_AFTER_RECORDED}{CORRECT_OR_MARK_IN_ERROR}"),
            visit: None,
        };
    }
    chart_command_failure(failure)
}

pub(super) fn chart_command_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => refusal(
            "idempotency_key_reused",
            "That entry was already submitted with different details. Try again.",
        ),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Clinical(failure) => clinical_command_failure(failure),
        CommandError::Perio(failure) => perio_command_failure(failure),
        CommandError::Claim(failure) => claim_refusal(failure),
        CommandError::Zone(failure) => zone_failure(failure),
        CommandError::Document(failure) => document_refusal(failure),
        other => ApiError::internal(other),
    }
}

pub(super) fn clinical_command_failure(failure: ClinicalError) -> ApiError {
    match failure {
        ClinicalError::UnknownChart
        | ClinicalError::UnknownHistoryEntry
        | ClinicalError::UnknownNote
        | ClinicalError::UnknownPlan
        | ClinicalError::UnknownPlanItem
        | ClinicalError::UnknownAppointment
        | ClinicalError::UnknownProcedure
        | ClinicalError::UnknownFinding
        | ClinicalError::UnknownPerioExam
        | ClinicalError::UnknownLabCase
        | ClinicalError::ItemOnAnotherChart => ApiError::NotFound,
        ClinicalError::ImportedChartIsReadOnly => refusal(
            "imported_chart_is_read_only",
            "This imported chart is read-only. Open the office chart to make changes.",
        ),
        ClinicalError::EntryEnteredInError => refusal(
            "entry_entered_in_error",
            "That entry has already been marked as entered in error.",
        ),
        ClinicalError::PerioExamFinished => refusal("perio_exam_finished", EXAM_FINISHED),
        ClinicalError::PerioExamAlreadyFinished => refusal(
            "perio_exam_already_finished",
            "This exam is already finished.",
        ),
        ClinicalError::EntryInactive => refusal(
            "entry_inactive",
            "That entry has already ended. Enter it in error if it was a mistake.",
        ),
        ClinicalError::InvalidBloodPressure => refusal(
            "invalid_blood_pressure",
            "Enter blood pressure as systolic/diastolic, such as 120/80, with a systolic of 50 to 300 and a diastolic of 20 to 200.",
        ),
        ClinicalError::DiastolicNotBelowSystolic => refusal(
            "diastolic_not_below_systolic",
            "The top number should be higher than the bottom one.",
        ),
        ClinicalError::InvalidPulse => refusal(
            "invalid_pulse",
            "Enter the pulse as a whole number from 20 to 250 beats per minute.",
        ),
        ClinicalError::InvalidAsaClass => {
            refusal("invalid_asa_class", "Choose an ASA class from I to VI.")
        }
        ClinicalError::InvalidTobaccoDetail => refusal(
            "invalid_tobacco_detail",
            "Tobacco is never, former, <10/day or 10+/day.",
        ),
        ClinicalError::InvalidHba1c => refusal(
            "invalid_hba1c",
            "Diabetes is none, hba1c unknown, or the HbA1c percent, for example 7.2.",
        ),
        ClinicalError::PremedRegimenRequired => refusal(
            "premed_regimen_required",
            "Enter the premedication regimen.",
        ),
        ClinicalError::UnknownRiskFlag => {
            refusal("unknown_risk_flag", "Choose a supported risk flag.")
        }
        ClinicalError::RiskFlagAlreadyActive => refusal(
            "risk_flag_already_active",
            "This chart already has that risk flag. Revise it or end it first.",
        ),
        ClinicalError::NoActivePremedFlag => refusal(
            "no_active_premed_flag",
            "This chart has no active premedication flag.",
        ),
        ClinicalError::ReasonRequired => {
            refusal("reason_required", "Enter a reason for this change.")
        }
        ClinicalError::NothingToReview => {
            refusal("nothing_to_review", "Choose at least one list to review.")
        }
        ClinicalError::AcknowledgmentSignerRequired => refusal(
            "acknowledgment_signer_required",
            "Enter the name of the person who signed.",
        ),
        ClinicalError::UnknownAcknowledgmentSigner => ApiError::NotFound,
        ClinicalError::AcknowledgmentDateInFuture => refusal(
            "acknowledgment_date_in_future",
            "The acknowledgment date cannot be in the future.",
        ),
        ClinicalError::ActiveAllergiesOnChart => refusal(
            "active_allergies_on_chart",
            "This chart has active allergies. Review them before recording no known allergies.",
        ),
        ClinicalError::NoteBodyRequired => refusal("note_body_required", "Enter the note text."),
        ClinicalError::NoteRevisionNotFound => refusal(
            "note_revision_not_found",
            "That note changed since it was shown. Reload the notes and sign again.",
        ),
        ClinicalError::NoteAlreadySigned => refusal(
            "note_already_signed",
            "That note is already signed. Correct the note to sign a new version.",
        ),
        ClinicalError::NoteNewerRevisionSigned => refusal(
            "note_newer_revision_signed",
            "A newer version of this note has already been signed.",
        ),
        ClinicalError::PlanItemNotAcceptable => refusal(
            "plan_item_not_acceptable",
            "That plan item cannot be accepted.",
        ),
        ClinicalError::PlanItemNotDeclinable => refusal(
            "plan_item_not_declinable",
            "That plan item is already declined.",
        ),
        ClinicalError::PlanVersionSuperseded => refusal(
            "plan_version_superseded",
            "That plan has changed. Reload the chart and try again.",
        ),
        ClinicalError::PlanItemDeclined => refusal(
            "plan_item_declined",
            "That plan item was declined. Accept it before sending lab work.",
        ),
        ClinicalError::PlanItemAlreadyCompleted => refusal(
            "plan_item_already_completed",
            "That plan item is already completed.",
        ),
        ClinicalError::PlanPhaseUnknown { phase } => ApiError::Refused {
            code: "plan_phase_unknown",
            message: format!("This plan has no phase {phase}."),
            visit: None,
        },
        ClinicalError::PlanAlternativesNeedTwo => refusal(
            "plan_alternatives_need_two",
            "Choose at least two plan items to offer as alternatives.",
        ),
        ClinicalError::PlanAlternativeNotProposed { item } => ApiError::Refused {
            code: "plan_alternative_not_proposed",
            message: format!(
                "Only proposed items can be offered as options. Change the decision on {item} first."
            ),
            visit: None,
        },
        ClinicalError::PlanOptionAlreadyDone => refusal(
            "plan_option_already_done",
            "Another option of this item was already done, so this one cannot be accepted.",
        ),
        ClinicalError::PlanAlternativeUnavailable => refusal(
            "plan_alternative_unavailable",
            "Each alternative must be an open item of the current plan that is not already offered with others.",
        ),
        ClinicalError::PlanAlternativeNotesMismatch => refusal(
            "plan_alternative_notes_mismatch",
            "Give one longevity note, or none, for each alternative.",
        ),
        ClinicalError::PlanEstimateChanged => refusal(
            "plan_estimate_changed",
            "The fee or estimate changed since it was shown, so nothing was recorded. Choose it again to see the current figures.",
        ),
        ClinicalError::PlanItemNotOnChart => refusal(
            "plan_item_not_on_chart",
            "That plan item is not on this chart. Open its chart to send the lab case.",
        ),
        ClinicalError::PlanItemHasLabCase => refusal(
            "plan_item_has_lab_case",
            "A lab case was sent for this plan item, so the plan entry can't be undone.",
        ),
        ClinicalError::NoLabCase => refusal(
            "no_lab_case",
            "There is no lab case to mark as received. Send one first.",
        ),
        ClinicalError::LabCaseAlreadyOut => refusal(
            "lab_case_already_out",
            "That lab case is already out at the lab. Mark it received when it comes back.",
        ),
        ClinicalError::LabCaseAlreadyBack => refusal(
            "lab_case_already_back",
            "That lab case is already back. Send it again to record a remake.",
        ),
        ClinicalError::LabCaseAlreadyReached => refusal(
            "lab_case_already_reached",
            "That lab case has already reached that step.",
        ),
        ClinicalError::LabCaseNeedsItems => refusal(
            "lab_case_needs_items",
            "Choose at least one plan item to send.",
        ),
        ClinicalError::LabCaseNeedsDentist => refusal(
            "lab_case_needs_dentist",
            "Choose a dentist to prescribe the case.",
        ),
        ClinicalError::LabCaseMaterialRequired => refusal(
            "lab_case_material_required",
            "Enter the material for the lab case.",
        ),
        ClinicalError::ImpressionAfterSend => refusal(
            "impression_after_send",
            "The impression date can't be after the day the case is sent.",
        ),
        ClinicalError::LabCaseOptionNotChosen { item } => ApiError::Refused {
            code: "lab_case_option_not_chosen",
            message: format!("Choose between the options before sending {item} to the lab."),
            visit: None,
        },
        ClinicalError::LabCaseDueBeforeSend => refusal(
            "lab_case_due_before_send",
            "The due date cannot be before the day the case goes out.",
        ),
        ClinicalError::LabCaseRemakeNeedsSameItems => refusal(
            "lab_case_remake_needs_same_items",
            "A remake sends every item of the case again together.",
        ),
        ClinicalError::LabCaseInvoiceNegative => refusal(
            "lab_case_invoice_negative",
            "The lab invoice amount cannot be less than zero.",
        ),
        ClinicalError::LabCaseVisitNotSeat => refusal(
            "lab_case_visit_not_seat",
            "That visit is not the seat visit for this lab case.",
        ),
        ClinicalError::LabCaseVisitNotLinked => refusal(
            "lab_case_visit_not_linked",
            "That visit is not linked to this lab case.",
        ),
        ClinicalError::LabCaseVisitIsTryIn => refusal(
            "lab_case_visit_is_try_in",
            "That visit is already the try-in for this lab case. Choose a different visit as the seat visit.",
        ),
        ClinicalError::PlanVersionNotSupersedable => refusal(
            "plan_version_not_supersedable",
            "That plan cannot be replaced.",
        ),
        ClinicalError::AfterPlanViewNeedsSeveralVisits => refusal(
            "after_plan_view_needs_several_visits",
            "Choose a plan with more than one visit to view the result after a visit.",
        ),
        ClinicalError::PlanVisitOutOfRange => refusal(
            "plan_visit_out_of_range",
            "Choose a visit that is in this plan.",
        ),
        ClinicalError::UnknownFindingType => {
            refusal("unknown_finding_type", "Choose a supported finding.")
        }
        ClinicalError::FindingNotRecorded => refusal(
            "finding_not_recorded",
            "That finding is no longer recorded. Reload the chart and try again.",
        ),
        ClinicalError::ProcedureHasPostedMoney => refusal(
            "procedure_has_posted_money",
            "That procedure has posted charges or payments. Resolve them before changing it.",
        ),
        ClinicalError::ProcedureMoneyFieldChanged => refusal(
            "procedure_money_field_changed",
            "That procedure has posted charges or payments, so only its tooth, surfaces, material or alloy can be corrected. Reverse the charge on the ledger to change its code, date, provider or office.",
        ),
        ClinicalError::ProcedureOnDraftClaim => refusal(
            "procedure_on_draft_claim",
            "That procedure is on a draft claim, so it can't be undone or marked entered in error. Discard the claim first.",
        ),
        ClinicalError::ProcedureOnSubmittedClaim => refusal(
            "procedure_on_submitted_claim",
            "That procedure is on a submitted claim, so it can't be changed until the claim is replaced or closed.",
        ),
        ClinicalError::CommandCreatedNoClinicalStream => refusal(
            "command_created_no_clinical_stream",
            "That entry has no chart changes to undo.",
        ),
        ClinicalError::CarryNotUndoable(cause) => refusal(
            "perio_carry_not_undoable",
            match cause {
                CarryUndoCause::ReadingsStand => CARRY_UNDO_READINGS,
                CarryUndoCause::Revised => CARRY_UNDO_REVISED,
                CarryUndoCause::Staged => CARRY_UNDO_STAGED,
                CarryUndoCause::Finished => CARRY_UNDO_FINISHED,
            },
        ),
        ClinicalError::StreamChangedAfterCommand => {
            refusal("stream_changed_after_command", CHANGED_AFTER_RECORDED)
        }
        ClinicalError::ReadingsAlreadyUndone => refusal(
            "readings_already_undone",
            "Those readings have already been undone.",
        ),
        ClinicalError::ToothTargetRequired => {
            refusal("tooth_target_required", "Choose a tooth for this finding.")
        }
        ClinicalError::ArchTargetRequired => refusal(
            "arch_target_required",
            "Choose the upper or lower arch for this finding.",
        ),
        ClinicalError::InvalidRegion => {
            refusal("invalid_region", "Choose a valid area of the mouth.")
        }
        ClinicalError::ExactlyOneToothOrRegion => refusal(
            "exactly_one_tooth_or_region",
            "Choose either a tooth or a region for this procedure.",
        ),
        ClinicalError::SurfacesWithoutTooth => refusal(
            "surfaces_without_tooth",
            "Choose a tooth for these surfaces.",
        ),
        ClinicalError::RegionNameRequired => refusal(
            "region_name_required",
            "Choose the area of the mouth for this procedure.",
        ),
        ClinicalError::RegionNameNotAllowed => refusal(
            "region_name_not_allowed",
            "Remove the area name for this procedure.",
        ),
        ClinicalError::NumberingSystemRequired => refusal(
            "numbering_system_required",
            "Choose a tooth numbering system for this procedure.",
        ),
        ClinicalError::SurfacesRequired => refusal(
            "surfaces_required",
            "Choose at least one tooth surface for this finding.",
        ),
        ClinicalError::SurfacesNotAllowed => refusal(
            "surfaces_not_allowed",
            "This finding applies to the whole tooth. Remove the surfaces.",
        ),
        ClinicalError::MaterialNotAllowed => refusal(
            "material_not_allowed",
            "This finding does not take a material. Remove the material.",
        ),
        ClinicalError::AlloyNotAllowed => refusal(
            "alloy_not_allowed",
            "Choose a metal material before adding an alloy.",
        ),
        ClinicalError::MaterialComesFromPlanItem => refusal(
            "material_comes_from_plan_item",
            "This procedure uses the planned material and alloy. Remove the material and alloy from this entry.",
        ),
        ClinicalError::LabelRequired => {
            refusal("label_required", "Enter a description for this finding.")
        }
        ClinicalError::MissingReasonNotAllowed => refusal(
            "missing_reason_not_allowed",
            "A missing-tooth reason is only allowed when recording a missing tooth.",
        ),
        ClinicalError::CauseNeedsOneEntry => refusal(
            "cause_needs_one_entry",
            "Choose one missing tooth or one extraction to give a cause.",
        ),
        ClinicalError::CauseNeedsExtraction => refusal(
            "cause_needs_extraction",
            "Only an extraction can be given a cause. Choose an extraction.",
        ),
        ClinicalError::CauseNotOfferedForExtraction => refusal(
            "cause_not_offered_for_extraction",
            "Choose periodontal, caries, trauma, unknown or other as the cause of an extraction.",
        ),
        ClinicalError::ToothShownMissing { tooth } => ApiError::Refused {
            code: "tooth_shown_missing",
            message: format!("Tooth {tooth} is shown missing; add a reason to chart on it anyway."),
            visit: None,
        },
        ClinicalError::UnknownShowPrimaryCommand => ApiError::NotFound,
        ClinicalError::UnknownReference(_) => refusal(
            "unknown_reference",
            "A selected record could not be found. Select it again and retry.",
        ),
        ClinicalError::InvalidEntryDate => {
            refusal("invalid_entry_date", "Choose a valid entry date.")
        }
        ClinicalError::CodeNotEffective => refusal(
            "code_not_effective",
            "That code was not valid on the date of service. Choose a code that was.",
        ),
        ClinicalError::NoCodeEdition => refusal(
            "no_code_edition",
            "No procedure codes are available for this date. Choose another entry date or add the codes.",
        ),
        ClinicalError::Zone(failure) => zone_failure(failure),
        ClinicalError::Database(failure) => ApiError::internal(failure),
    }
}

fn perio_command_failure(failure: PerioError) -> ApiError {
    match failure {
        PerioError::Clinical(failure) => clinical_command_failure(failure),
        PerioError::NoEntries => refusal("no_entries", "Enter at least one reading."),
        PerioError::NoSites => refusal("no_sites", "Choose at least one site for the reading."),
        PerioError::NothingToSet => refusal(
            "nothing_to_set",
            "Enter a depth, bleeding, suppuration, recession, mobility, furcation or mucogingival reading.",
        ),
        PerioError::InvalidToothRange => refusal(
            "invalid_tooth_range",
            "Choose a tooth range from 1 to 32, with the first tooth before the last.",
        ),
        PerioError::DepthOutOfRange => refusal(
            "depth_out_of_range",
            "Enter a pocket depth from 0 to 15 mm.",
        ),
        PerioError::UnderWithDepth => {
            refusal("perio_under_with_depth", "Give a depth or under, not both.")
        }
        PerioError::RecessionOutOfRange => refusal(
            "recession_out_of_range",
            "Enter recession from -15 to 15 mm.",
        ),
        PerioError::MobilityOutOfRange => {
            refusal("mobility_out_of_range", "Enter mobility from 0 to 3.")
        }
        PerioError::FurcationOutOfRange => {
            refusal("furcation_out_of_range", "Enter furcation from 0 to 3.")
        }
        PerioError::FurcationSiteInvalid { tooth } => ApiError::Refused {
            code: "perio_furcation_site",
            message: format!("Tooth {tooth} has no furcation."),
            visit: None,
        },
        PerioError::MgjOutOfRange => refusal("mgj_out_of_range", "Enter MGJ from 0 to 15 mm."),
        PerioError::InvalidTooth => refusal("invalid_tooth", "Choose a tooth from 1 to 32."),
        PerioError::FillEmptyOnlyPart => refusal(
            "perio_band_part",
            "A band fills depth, bleeding, suppuration and recession only.",
        ),
        PerioError::StageOutOfRange => {
            refusal("stage_out_of_range", "Choose a stage from I to IV.")
        }
        PerioError::BoneLossOutOfRange => refusal("bone_loss_out_of_range", BONE_LOSS_OUT_OF_RANGE),
        PerioError::ToothMissing { .. } => refusal(
            "tooth_missing",
            "That tooth is shown missing. Choose a tooth that is present.",
        ),
        PerioError::ToothTakesNoReadings { tooth, reason } => ApiError::Refused {
            code: "tooth_takes_no_readings",
            message: match reason {
                NoReadingsReason::Pontic => {
                    format!("#{tooth} is a pontic and takes no perio readings.")
                }
                NoReadingsReason::Unerupted => {
                    format!("#{tooth} is unerupted and takes no perio readings.")
                }
            },
            visit: None,
        },
        PerioError::BandFilled { bands } => ApiError::Refused {
            code: "perio_band_filled",
            message: band_filled_message(&bands),
            visit: None,
        },
        PerioError::ExamIncomplete {
            unassessed,
            eligible,
        } => ApiError::Refused {
            code: "perio_exam_incomplete",
            message: format!("{unassessed} of {eligible} eligible sites are not assessed."),
            visit: None,
        },
        PerioError::ExamOnDate { is_today } => refusal(
            "perio_exam_on_date",
            if is_today {
                CARRIED_TODAY_HAS_EXAM
            } else {
                CARRIED_DATE_HAS_EXAM
            },
        ),
        PerioError::SourceInvalid => refusal("perio_source_invalid", CARRIED_SOURCE_INVALID),
        PerioError::ExamNotFinished => refusal(
            "perio_exam_not_finished",
            "Finish the perio exam before deciding on SRP recommendations.",
        ),
        PerioError::QuadrantNotRecommended => refusal(
            "quadrant_not_recommended",
            "That quadrant does not meet the SRP recommendation threshold.",
        ),
        PerioError::SrpDecisionAlreadyRecorded => refusal(
            "srp_decision_already_recorded",
            "An SRP decision has already been recorded for that quadrant.",
        ),
        PerioError::OverrideReasonRequired => refusal(
            "override_reason_required",
            "Enter a reason to override the SRP recommendation.",
        ),
        PerioError::SrpCodeNotConfigured => refusal(
            "srp_code_not_configured",
            "No D4341 procedure code is configured for this practice.",
        ),
        PerioError::FinalizedDeleteForbidden => refusal(
            "finalized_perio_delete_forbidden",
            "Practice policy forbids deleting or entering a finalized periodontal exam in error.",
        ),
        PerioError::SiteConflict {
            tooth,
            site,
            committed_depth_mm,
            attempted_depth_mm,
            current_revision,
        } => {
            let message = match (committed_depth_mm, attempted_depth_mm) {
                (Some(committed), Some(attempted)) => format!(
                    "Conflict at #{tooth} {}: committed {committed} mm, attempted {attempted} mm. Reload or resolve to overwrite.",
                    site.as_str()
                ),
                _ => format!(
                    "Conflict at #{tooth} {}: another edit changed this site. Reload or resolve to overwrite.",
                    site.as_str()
                ),
            };
            ApiError::PerioSiteConflict {
                message,
                tooth,
                site: site.into(),
                committed_depth_mm,
                attempted_depth_mm,
                current_revision,
            }
        }
        PerioError::Database(failure) => ApiError::internal(failure),
    }
}

fn band_filled_message(bands: &[FilledBand]) -> String {
    let named: Vec<String> = bands.iter().map(filled_band_name).collect();
    format!(
        "{} sites already have readings; name a site to change one",
        named.join(" and ")
    )
}

fn filled_band_name(band: &FilledBand) -> String {
    let teeth: Vec<String> = band.teeth.iter().map(|tooth| format!("#{tooth}")).collect();
    let sites = if band.sites == BUCCAL_BAND {
        "buccal".to_string()
    } else if band.sites == LINGUAL_BAND {
        "lingual".to_string()
    } else {
        band.sites
            .iter()
            .map(|site| site.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!("{} {sites}", teeth.join(", "))
}

#[cfg(test)]
mod chart_refusal_tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use prakari::claims::ClaimError;
    use serde_json::Value;

    async fn assert_refusal(failure: ClinicalError, code: &str, message: &str) {
        let response = chart_command_failure(CommandError::Clinical(failure)).into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], code);
        assert_eq!(body["message"], message);
    }

    #[tokio::test]
    async fn active_allergies_on_chart_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::ActiveAllergiesOnChart,
            "active_allergies_on_chart",
            "This chart has active allergies. Review them before recording no known allergies.",
        )
        .await;
    }

    #[tokio::test]
    async fn note_body_required_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::NoteBodyRequired,
            "note_body_required",
            "Enter the note text.",
        )
        .await;
    }

    #[tokio::test]
    async fn note_already_signed_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::NoteAlreadySigned,
            "note_already_signed",
            "That note is already signed. Correct the note to sign a new version.",
        )
        .await;
    }

    #[tokio::test]
    async fn note_newer_revision_signed_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::NoteNewerRevisionSigned,
            "note_newer_revision_signed",
            "A newer version of this note has already been signed.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_item_not_acceptable_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanItemNotAcceptable,
            "plan_item_not_acceptable",
            "That plan item cannot be accepted.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_item_not_declinable_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanItemNotDeclinable,
            "plan_item_not_declinable",
            "That plan item is already declined.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_version_superseded_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanVersionSuperseded,
            "plan_version_superseded",
            "That plan has changed. Reload the chart and try again.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_version_not_supersedable_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanVersionNotSupersedable,
            "plan_version_not_supersedable",
            "That plan cannot be replaced.",
        )
        .await;
    }

    #[tokio::test]
    async fn after_plan_view_needs_several_visits_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::AfterPlanViewNeedsSeveralVisits,
            "after_plan_view_needs_several_visits",
            "Choose a plan with more than one visit to view the result after a visit.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_visit_out_of_range_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanVisitOutOfRange,
            "plan_visit_out_of_range",
            "Choose a visit that is in this plan.",
        )
        .await;
    }

    #[tokio::test]
    async fn finding_not_recorded_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::FindingNotRecorded,
            "finding_not_recorded",
            "That finding is no longer recorded. Reload the chart and try again.",
        )
        .await;
    }

    #[tokio::test]
    async fn procedure_on_draft_claim_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::ProcedureOnDraftClaim,
            "procedure_on_draft_claim",
            "That procedure is on a draft claim, so it can't be undone or marked entered in error. Discard the claim first.",
        )
        .await;
    }

    #[tokio::test]
    async fn procedure_on_submitted_claim_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::ProcedureOnSubmittedClaim,
            "procedure_on_submitted_claim",
            "That procedure is on a submitted claim, so it can't be changed until the claim is replaced or closed.",
        )
        .await;
    }

    #[tokio::test]
    async fn procedure_money_field_changed_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::ProcedureMoneyFieldChanged,
            "procedure_money_field_changed",
            "That procedure has posted charges or payments, so only its tooth, surfaces, material or alloy can be corrected. Reverse the charge on the ledger to change its code, date, provider or office.",
        )
        .await;
    }

    #[tokio::test]
    async fn plan_item_declined_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PlanItemDeclined,
            "plan_item_declined",
            "That plan item was declined. Accept it before sending lab work.",
        )
        .await;
    }

    #[tokio::test]
    async fn code_not_effective_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::CodeNotEffective,
            "code_not_effective",
            "That code was not valid on the date of service. Choose a code that was.",
        )
        .await;
    }

    #[tokio::test]
    async fn exactly_one_tooth_or_region_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::ExactlyOneToothOrRegion,
            "exactly_one_tooth_or_region",
            "Choose either a tooth or a region for this procedure.",
        )
        .await;
    }

    #[tokio::test]
    async fn entry_inactive_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::EntryInactive,
            "entry_inactive",
            "That entry has already ended. Enter it in error if it was a mistake.",
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_blood_pressure_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::InvalidBloodPressure,
            "invalid_blood_pressure",
            "Enter blood pressure as systolic/diastolic, such as 120/80, with a systolic of 50 to 300 and a diastolic of 20 to 200.",
        )
        .await;
    }

    #[tokio::test]
    async fn diastolic_not_below_systolic_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::DiastolicNotBelowSystolic,
            "diastolic_not_below_systolic",
            "The top number should be higher than the bottom one.",
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_pulse_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::InvalidPulse,
            "invalid_pulse",
            "Enter the pulse as a whole number from 20 to 250 beats per minute.",
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_asa_class_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::InvalidAsaClass,
            "invalid_asa_class",
            "Choose an ASA class from I to VI.",
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_tobacco_detail_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::InvalidTobaccoDetail,
            "invalid_tobacco_detail",
            "Tobacco is never, former, <10/day or 10+/day.",
        )
        .await;
    }

    #[tokio::test]
    async fn invalid_hba1c_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::InvalidHba1c,
            "invalid_hba1c",
            "Diabetes is none, hba1c unknown, or the HbA1c percent, for example 7.2.",
        )
        .await;
    }

    #[tokio::test]
    async fn premed_regimen_required_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::PremedRegimenRequired,
            "premed_regimen_required",
            "Enter the premedication regimen.",
        )
        .await;
    }

    #[tokio::test]
    async fn unknown_risk_flag_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::UnknownRiskFlag,
            "unknown_risk_flag",
            "Choose a supported risk flag.",
        )
        .await;
    }

    #[tokio::test]
    async fn risk_flag_already_active_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::RiskFlagAlreadyActive,
            "risk_flag_already_active",
            "This chart already has that risk flag. Revise it or end it first.",
        )
        .await;
    }

    #[tokio::test]
    async fn no_active_premed_flag_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::NoActivePremedFlag,
            "no_active_premed_flag",
            "This chart has no active premedication flag.",
        )
        .await;
    }

    #[tokio::test]
    async fn surfaces_without_tooth_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::SurfacesWithoutTooth,
            "surfaces_without_tooth",
            "Choose a tooth for these surfaces.",
        )
        .await;
    }

    #[tokio::test]
    async fn region_name_required_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::RegionNameRequired,
            "region_name_required",
            "Choose the area of the mouth for this procedure.",
        )
        .await;
    }

    #[tokio::test]
    async fn region_name_not_allowed_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::RegionNameNotAllowed,
            "region_name_not_allowed",
            "Remove the area name for this procedure.",
        )
        .await;
    }

    #[tokio::test]
    async fn numbering_system_required_returns_a_staff_sentence() {
        assert_refusal(
            ClinicalError::NumberingSystemRequired,
            "numbering_system_required",
            "Choose a tooth numbering system for this procedure.",
        )
        .await;
    }

    #[tokio::test]
    async fn a_claim_refusal_reached_through_a_chart_command_returns_its_staff_sentence() {
        let response = chart_command_failure(CommandError::Claim(ClaimError::CoverageNotInForce))
            .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], "coverage_not_in_force");
        assert_eq!(
            body["message"],
            "That coverage is not in force. Choose another coverage or check its dates."
        );
    }
}
