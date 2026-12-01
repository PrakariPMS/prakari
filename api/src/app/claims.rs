use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use prakari::claims::{
    self, ClaimError, EobLine, EobPayment, InsurerPaymentMethod, NewEob, NewRecoupment, Problem,
};
use prakari::clinical::ClinicalError;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::receipts::ReceiptError;
use prakari::remittance::RemittanceError;
use prakari::remittance_import::{self, ImportError};

use super::ledger::{money_failure, receipt_refusal};
use super::{ApiError, AppState, Authenticated, dollars, payload_hash, refusal};
use crate::payload::{
    AttachClaimDocumentsRequest, AttachableDocumentPayload, ClaimActionRequest,
    ClaimCreatedPayload, ClaimEventPayload, CreateClaimRequest, DenyClaimRequest, EobPostedPayload,
    ImportRemittanceRequest, ImportedRemittancesPayload, InsurerMethodPayload,
    PatientClaimsPayload, PostEobRequest, RecoupmentPostedPayload, RecoupmentRequest,
    RejectClaimRequest, SubmitClaimRequest, UnpostPaymentRequest, UnpostedPaymentPayload,
};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/patients/{patient_id}/claims",
            get(read_claims).post(post_claim),
        )
        .route(
            "/patients/{patient_id}/claims/attachable-documents",
            get(read_attachable_documents),
        )
        .route(
            "/claims/{claim_id}/attachments",
            post(post_claim_attachments),
        )
        .route("/claims/{claim_id}/submit", post(post_claim_submit))
        .route("/claims/{claim_id}/reject", post(post_claim_reject))
        .route("/claims/{claim_id}/deny", post(post_claim_deny))
        .route("/claims/{claim_id}/eob", post(post_claim_eob))
        .route(
            "/claims/{claim_id}/recoupments",
            post(post_claim_recoupment),
        )
        .route(
            "/claims/{claim_id}/unpost-payment",
            post(post_claim_unpost_payment),
        )
        .route("/claims/{claim_id}/close", post(post_claim_close))
        .route("/claims/{claim_id}/discard", post(post_claim_discard))
        .route("/claims/{claim_id}/replace", post(post_claim_replace))
        .route("/remittances", post(post_remittance))
}

pub(super) fn claim_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::Claim(failure) => claim_refusal(failure),
        CommandError::Receipt(ReceiptError::ChargeNotPosted { code }) => ApiError::Refused {
            code: "charge_not_posted",
            message: format!("Post the charge for {code} before posting this EOB"),
            visit: None,
        },
        other => money_failure(other),
    }
}

pub(super) fn claim_refusal(failure: ClaimError) -> ApiError {
    match failure {
        ClaimError::UnknownClaim | ClaimError::UnknownPatient => ApiError::NotFound,
        ClaimError::UnknownCoverage => ApiError::UnknownResource("unknown_coverage"),
        ClaimError::UnknownProcedure | ClaimError::ProcedureOnAnotherChart => {
            ApiError::UnknownResource("unknown_procedure")
        }
        ClaimError::NoProcedures | ClaimError::NoDocuments => ApiError::MalformedBody,
        ClaimError::Chart(inner) => match inner {
            ClinicalError::ImportedChartIsReadOnly => refusal(
                "imported_chart_is_read_only",
                "This chart was imported, so it cannot be changed.",
            ),
            ClinicalError::UnknownChart => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownChart))
            }
            ClinicalError::UnknownHistoryEntry => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownHistoryEntry))
            }
            ClinicalError::EntryEnteredInError => {
                ApiError::internal(ClaimError::Chart(ClinicalError::EntryEnteredInError))
            }
            ClinicalError::ReasonRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ReasonRequired))
            }
            ClinicalError::ActiveAllergiesOnChart => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ActiveAllergiesOnChart))
            }
            ClinicalError::EntryInactive => {
                ApiError::internal(ClaimError::Chart(ClinicalError::EntryInactive))
            }
            ClinicalError::InvalidBloodPressure => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidBloodPressure))
            }
            ClinicalError::DiastolicNotBelowSystolic => {
                ApiError::internal(ClaimError::Chart(ClinicalError::DiastolicNotBelowSystolic))
            }
            ClinicalError::InvalidPulse => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidPulse))
            }
            ClinicalError::InvalidAsaClass => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidAsaClass))
            }
            ClinicalError::InvalidTobaccoDetail => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidTobaccoDetail))
            }
            ClinicalError::InvalidHba1c => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidHba1c))
            }
            ClinicalError::PremedRegimenRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PremedRegimenRequired))
            }
            ClinicalError::UnknownRiskFlag => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownRiskFlag))
            }
            ClinicalError::RiskFlagAlreadyActive => {
                ApiError::internal(ClaimError::Chart(ClinicalError::RiskFlagAlreadyActive))
            }
            ClinicalError::NoActivePremedFlag => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoActivePremedFlag))
            }
            ClinicalError::NothingToReview => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NothingToReview))
            }
            ClinicalError::UnknownNote => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownNote))
            }
            ClinicalError::NoteBodyRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoteBodyRequired))
            }
            ClinicalError::NoteRevisionNotFound => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoteRevisionNotFound))
            }
            ClinicalError::NoteAlreadySigned => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoteAlreadySigned))
            }
            ClinicalError::NoteNewerRevisionSigned => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoteNewerRevisionSigned))
            }
            ClinicalError::UnknownPlan => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownPlan))
            }
            ClinicalError::UnknownPlanItem => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownPlanItem))
            }
            ClinicalError::PlanItemNotAcceptable => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemNotAcceptable))
            }
            ClinicalError::PlanItemNotDeclinable => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemNotDeclinable))
            }
            ClinicalError::PlanVersionSuperseded => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanVersionSuperseded))
            }
            ClinicalError::PlanItemDeclined => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemDeclined))
            }
            ClinicalError::PlanItemAlreadyCompleted => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemAlreadyCompleted))
            }
            ClinicalError::PlanPhaseUnknown { phase } => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanPhaseUnknown { phase }))
            }
            ClinicalError::PlanAlternativesNeedTwo => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanAlternativesNeedTwo))
            }
            ClinicalError::PlanAlternativeNotProposed { item } => ApiError::internal(
                ClaimError::Chart(ClinicalError::PlanAlternativeNotProposed { item }),
            ),
            ClinicalError::PlanOptionAlreadyDone => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanOptionAlreadyDone))
            }
            ClinicalError::PlanAlternativeUnavailable => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanAlternativeUnavailable))
            }
            ClinicalError::PlanAlternativeNotesMismatch => ApiError::internal(ClaimError::Chart(
                ClinicalError::PlanAlternativeNotesMismatch,
            )),
            ClinicalError::PlanEstimateChanged => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanEstimateChanged))
            }
            ClinicalError::PlanItemNotOnChart => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemNotOnChart))
            }
            ClinicalError::PlanItemHasLabCase => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanItemHasLabCase))
            }
            ClinicalError::NoLabCase => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoLabCase))
            }
            ClinicalError::UnknownLabCase => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownLabCase))
            }
            ClinicalError::LabCaseInvoiceNegative => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseInvoiceNegative))
            }
            ClinicalError::LabCaseAlreadyOut => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseAlreadyOut))
            }
            ClinicalError::LabCaseAlreadyBack => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseAlreadyBack))
            }
            ClinicalError::LabCaseAlreadyReached => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseAlreadyReached))
            }
            ClinicalError::LabCaseNeedsItems => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseNeedsItems))
            }
            ClinicalError::LabCaseNeedsDentist => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseNeedsDentist))
            }
            ClinicalError::LabCaseMaterialRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseMaterialRequired))
            }
            ClinicalError::ImpressionAfterSend => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ImpressionAfterSend))
            }
            ClinicalError::LabCaseOptionNotChosen { item } => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseOptionNotChosen {
                    item,
                }))
            }
            ClinicalError::LabCaseDueBeforeSend => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseDueBeforeSend))
            }
            ClinicalError::LabCaseRemakeNeedsSameItems => ApiError::internal(ClaimError::Chart(
                ClinicalError::LabCaseRemakeNeedsSameItems,
            )),
            ClinicalError::LabCaseVisitNotSeat => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseVisitNotSeat))
            }
            ClinicalError::LabCaseVisitNotLinked => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseVisitNotLinked))
            }
            ClinicalError::LabCaseVisitIsTryIn => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabCaseVisitIsTryIn))
            }
            ClinicalError::PlanVersionNotSupersedable => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanVersionNotSupersedable))
            }
            ClinicalError::UnknownAppointment => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownAppointment))
            }
            ClinicalError::UnknownProcedure => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownProcedure))
            }
            ClinicalError::ItemOnAnotherChart => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ItemOnAnotherChart))
            }
            ClinicalError::AfterPlanViewNeedsSeveralVisits => ApiError::internal(
                ClaimError::Chart(ClinicalError::AfterPlanViewNeedsSeveralVisits),
            ),
            ClinicalError::PlanVisitOutOfRange => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PlanVisitOutOfRange))
            }
            ClinicalError::UnknownFindingType => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownFindingType))
            }
            ClinicalError::UnknownFinding => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownFinding))
            }
            ClinicalError::UnknownPerioExam => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownPerioExam))
            }
            ClinicalError::PerioExamFinished => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PerioExamFinished))
            }
            ClinicalError::PerioExamAlreadyFinished => {
                ApiError::internal(ClaimError::Chart(ClinicalError::PerioExamAlreadyFinished))
            }
            ClinicalError::FindingNotRecorded => {
                ApiError::internal(ClaimError::Chart(ClinicalError::FindingNotRecorded))
            }
            ClinicalError::ProcedureHasPostedMoney => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ProcedureHasPostedMoney))
            }
            ClinicalError::ProcedureMoneyFieldChanged => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ProcedureMoneyFieldChanged))
            }
            ClinicalError::ProcedureOnDraftClaim => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ProcedureOnDraftClaim))
            }
            ClinicalError::ProcedureOnSubmittedClaim => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ProcedureOnSubmittedClaim))
            }
            ClinicalError::CommandCreatedNoClinicalStream => ApiError::internal(ClaimError::Chart(
                ClinicalError::CommandCreatedNoClinicalStream,
            )),
            ClinicalError::StreamChangedAfterCommand => {
                ApiError::internal(ClaimError::Chart(ClinicalError::StreamChangedAfterCommand))
            }
            ClinicalError::CarryNotUndoable(cause) => {
                ApiError::internal(ClaimError::Chart(ClinicalError::CarryNotUndoable(cause)))
            }
            ClinicalError::ReadingsAlreadyUndone => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ReadingsAlreadyUndone))
            }
            ClinicalError::ToothTargetRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ToothTargetRequired))
            }
            ClinicalError::ArchTargetRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ArchTargetRequired))
            }
            ClinicalError::InvalidRegion => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidRegion))
            }
            ClinicalError::SurfacesRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::SurfacesRequired))
            }
            ClinicalError::SurfacesNotAllowed => {
                ApiError::internal(ClaimError::Chart(ClinicalError::SurfacesNotAllowed))
            }
            ClinicalError::MaterialNotAllowed => {
                ApiError::internal(ClaimError::Chart(ClinicalError::MaterialNotAllowed))
            }
            ClinicalError::AlloyNotAllowed => {
                ApiError::internal(ClaimError::Chart(ClinicalError::AlloyNotAllowed))
            }
            ClinicalError::MaterialComesFromPlanItem => {
                ApiError::internal(ClaimError::Chart(ClinicalError::MaterialComesFromPlanItem))
            }
            ClinicalError::LabelRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::LabelRequired))
            }
            ClinicalError::MissingReasonNotAllowed => {
                ApiError::internal(ClaimError::Chart(ClinicalError::MissingReasonNotAllowed))
            }
            ClinicalError::CauseNeedsOneEntry => {
                ApiError::internal(ClaimError::Chart(ClinicalError::CauseNeedsOneEntry))
            }
            ClinicalError::CauseNeedsExtraction => {
                ApiError::internal(ClaimError::Chart(ClinicalError::CauseNeedsExtraction))
            }
            ClinicalError::CauseNotOfferedForExtraction => ApiError::internal(ClaimError::Chart(
                ClinicalError::CauseNotOfferedForExtraction,
            )),
            ClinicalError::ToothShownMissing { tooth } => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ToothShownMissing {
                    tooth,
                }))
            }
            ClinicalError::UnknownShowPrimaryCommand => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownShowPrimaryCommand))
            }
            ClinicalError::UnknownReference(inner) => {
                ApiError::internal(ClaimError::Chart(ClinicalError::UnknownReference(inner)))
            }
            ClinicalError::NoCodeEdition => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NoCodeEdition))
            }
            ClinicalError::CodeNotEffective => {
                ApiError::internal(ClaimError::Chart(ClinicalError::CodeNotEffective))
            }
            ClinicalError::ExactlyOneToothOrRegion => {
                ApiError::internal(ClaimError::Chart(ClinicalError::ExactlyOneToothOrRegion))
            }
            ClinicalError::SurfacesWithoutTooth => {
                ApiError::internal(ClaimError::Chart(ClinicalError::SurfacesWithoutTooth))
            }
            ClinicalError::RegionNameRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::RegionNameRequired))
            }
            ClinicalError::RegionNameNotAllowed => {
                ApiError::internal(ClaimError::Chart(ClinicalError::RegionNameNotAllowed))
            }
            ClinicalError::NumberingSystemRequired => {
                ApiError::internal(ClaimError::Chart(ClinicalError::NumberingSystemRequired))
            }
            ClinicalError::InvalidEntryDate => {
                ApiError::internal(ClaimError::Chart(ClinicalError::InvalidEntryDate))
            }
            ClinicalError::AcknowledgmentSignerRequired => ApiError::internal(ClaimError::Chart(
                ClinicalError::AcknowledgmentSignerRequired,
            )),
            ClinicalError::UnknownAcknowledgmentSigner => ApiError::internal(ClaimError::Chart(
                ClinicalError::UnknownAcknowledgmentSigner,
            )),
            ClinicalError::AcknowledgmentDateInFuture => {
                ApiError::internal(ClaimError::Chart(ClinicalError::AcknowledgmentDateInFuture))
            }
            ClinicalError::Zone(inner) => {
                ApiError::internal(ClaimError::Chart(ClinicalError::Zone(inner)))
            }
            ClinicalError::Database(inner) => {
                ApiError::internal(ClaimError::Chart(ClinicalError::Database(inner)))
            }
        },
        ClaimError::ProcedureOnActiveClaim => refusal(
            "procedure_on_active_claim",
            "That procedure is already on an open claim.",
        ),
        ClaimError::ProcedureEnteredInError => refusal(
            "procedure_entered_in_error",
            "That procedure was entered in error and cannot be claimed.",
        ),
        ClaimError::ProcedureNotCompleted => refusal(
            "procedure_not_completed",
            "Complete the procedure before claiming it.",
        ),
        ClaimError::ProcedureHasNoFee => refusal(
            "procedure_has_no_fee",
            "Set a fee on that procedure before claiming it.",
        ),
        ClaimError::CoverageNotInForce => refusal(
            "coverage_not_in_force",
            "That coverage is not in force. Choose another coverage or check its dates.",
        ),
        ClaimError::NoAllowedFee => refusal(
            "no_allowed_fee",
            "The carrier's allowed fees have no fee for that procedure. Add one before claiming it.",
        ),
        ClaimError::AlreadySubmitted => refusal(
            "claim_already_submitted",
            "This claim has already been submitted.",
        ),
        ClaimError::NotSubmitted => refusal(
            "claim_not_submitted",
            "Submit the claim before posting its EOB or closing it.",
        ),
        ClaimError::AlreadyAdjudicated => refusal(
            "claim_already_adjudicated",
            "This claim already has its EOB posted.",
        ),
        ClaimError::AlreadyRejected => refusal(
            "claim_already_rejected",
            "The payer rejected this claim. Replace it or close it.",
        ),
        ClaimError::AlreadyDenied => {
            refusal("claim_already_denied", "The payer denied this claim.")
        }
        ClaimError::NotRefused => refusal(
            "claim_not_refused",
            "Only a claim the payer rejected or denied can be replaced.",
        ),
        ClaimError::LinkedClaim => refusal(
            "claim_is_linked",
            "This claim is linked to another claim, so it cannot be discarded. Close it instead.",
        ),
        ClaimError::FollowClaimLineChanged => refusal(
            "follow_claim_line_changed",
            "That procedure is on a claim to the next payer, so its fee and code cannot change. Close that claim first.",
        ),
        ClaimError::RefusalCodeRequired => {
            refusal("refusal_code_required", "Enter the payer's code.")
        }
        ClaimError::RefusalTextRequired => {
            refusal("refusal_text_required", "Enter the payer's reason.")
        }
        ClaimError::AppealDeadlineRequired => {
            refusal("appeal_deadline_required", "Enter the appeal deadline.")
        }
        ClaimError::AlreadyClosed => refusal("claim_already_closed", "This claim is closed."),
        ClaimError::AlreadyDiscarded => {
            refusal("claim_already_discarded", "This claim was discarded.")
        }
        ClaimError::EobAmountNegative => {
            refusal("eob_amount_negative", "EOB amounts cannot be negative.")
        }
        ClaimError::EobLinesDoNotMatchClaim => refusal(
            "eob_lines_do_not_match_claim",
            "The EOB needs exactly one line for each procedure on the claim.",
        ),
        ClaimError::EobChangesNothing => refusal(
            "eob_changes_nothing",
            "This EOB moves no money, so it would change nothing. Enter what the payer paid or wrote off, enter the rest as the patient's share, or close the claim.",
        ),
        ClaimError::EobDoesNotBalance {
            code,
            fee_cents,
            accounted_cents,
            procedure_id: _procedure_id,
        } => ApiError::Refused {
            code: "eob_does_not_balance",
            message: format!(
                "{code}: write-off, paid and patient add up to {} but the fee is {}",
                dollars(accounted_cents),
                dollars(fee_cents)
            ),
            visit: None,
        },
        ClaimError::EobAllowedBelowPaid {
            code,
            allowed_cents,
            paid_cents,
            procedure_id: _procedure_id,
        } => ApiError::Refused {
            code: "eob_allowed_below_paid",
            message: format!(
                "Line {code}: the allowed amount ({}) cannot be less than the amount paid ({}).",
                dollars(allowed_cents),
                dollars(paid_cents)
            ),
            visit: None,
        },
        ClaimError::BalanceBillingBlocked {
            code,
            contracted_allowed_cents,
            attempted_cents,
            overridable,
            procedure_id: _procedure_id,
        } => ApiError::BalanceBillingBlocked {
            message: format!(
                "Patient cannot be billed above the contracted allowed amount of {} for {code}. A manager override with a reason is required.",
                dollars(contracted_allowed_cents),
            ),
            procedure_code: code,
            contracted_allowed_cents,
            attempted_cents,
            overridable,
        },
        ClaimError::BalanceBillingOverrideReasonRequired => refusal(
            "balance_billing_override_reason_required",
            "A reason is required to bill above the contracted amount.",
        ),
        ClaimError::EobExceedsCharge {
            code,
            left_cents,
            requested_cents,
            procedure_id: _procedure_id,
        } => ApiError::Refused {
            code: "eob_exceeds_charge",
            message: format!(
                "Line {code}: only {} is left on this charge after earlier insurance payments and write-offs, so {} cannot be posted.",
                dollars(left_cents),
                dollars(requested_cents)
            ),
            visit: None,
        },
        ClaimError::EobDisplacesPatientPayments {
            carrier,
            codes,
            displaced_cents,
        } => ApiError::EobDisplacesPatientPayments {
            message: format!(
                "{carrier} is paying {amount} that the patient already paid on {codes}. Move {amount} of the patient's payments to credit?",
                amount = dollars(displaced_cents),
                codes = codes.join(", ")
            ),
            displaced_cents,
        },
        ClaimError::Receipt(failure) => receipt_refusal(failure),
        ClaimError::AlreadyCreated => ApiError::internal(ClaimError::AlreadyCreated),
        ClaimError::UnknownCarrier => ApiError::internal(ClaimError::UnknownCarrier),
        ClaimError::ClaimCarrierMismatch => ApiError::internal(ClaimError::ClaimCarrierMismatch),
        ClaimError::ProcedureNotOnClaim => refusal(
            "procedure_not_on_claim",
            "That procedure is not on this claim.",
        ),
        ClaimError::RecoupmentReasonCodeEmpty => refusal(
            "recoupment_reason_code_empty",
            "Enter a reason code or leave it blank.",
        ),
        ClaimError::RecoupmentExceedsPaid {
            recoupable_cents,
            requested_cents,
        } => ApiError::Refused {
            code: "recoupment_exceeds_paid",
            message: format!(
                "Only {} paid on this claim line can be recouped, so {} cannot be posted.",
                dollars(recoupable_cents),
                dollars(requested_cents)
            ),
            visit: None,
        },
        ClaimError::UnknownHeldPayment => ApiError::UnknownResource("unknown_held_payment"),
        ClaimError::HeldPaymentOfAnotherPayer => refusal(
            "held_payment_of_another_payer",
            "That payment came from another payer than this claim bills.",
        ),
        ClaimError::HeldPaymentNeedsAnAmount => refusal(
            "held_payment_needs_an_amount",
            "This EOB pays nothing, so there is nothing to take from a held payment.",
        ),
        ClaimError::HeldPaymentTooSmall {
            remainder_cents,
            paid_cents,
        } => ApiError::Refused {
            code: "held_payment_too_small",
            message: format!(
                "That held payment has only {} left, so it cannot cover the {} this EOB pays.",
                dollars(remainder_cents),
                dollars(paid_cents)
            ),
            visit: None,
        },
        ClaimError::UnpostReasonRequired => {
            refusal("unpost_reason_required", "A reason is required.")
        }
        ClaimError::NoPayerPaymentStands => refusal(
            "no_payer_payment_stands",
            "No payer payment stands on this claim.",
        ),
        ClaimError::PaymentAlreadyRecouped => refusal(
            "payment_already_recouped",
            "The payer already took part of this payment back, so it cannot be un-posted.",
        ),
        ClaimError::UnknownDocument => refusal("unknown_document", "That document is not known."),
        ClaimError::DocumentOnAnotherChart => refusal(
            "document_on_another_chart",
            "That document is on another chart.",
        ),
        ClaimError::DocumentNotRegistered => refusal(
            "document_not_registered",
            "That document was entered in error and cannot be attached.",
        ),
        ClaimError::ScrubFailed { problems } => ApiError::Refused {
            code: "claim_scrub_failed",
            message: scrub_failed_sentence(&problems),
            visit: None,
        },
        ClaimError::Journal(inner) => ApiError::internal(ClaimError::Journal(inner)),
        ClaimError::Database(inner) => ApiError::internal(ClaimError::Database(inner)),
    }
}

fn scrub_failed_sentence(problems: &[Problem]) -> String {
    let reasons: Vec<&str> = problems
        .iter()
        .map(|problem| problem.message.as_str())
        .collect();
    format!("This claim cannot be submitted yet. {}", reasons.join(" "))
}

async fn read_attachable_documents(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<Vec<AttachableDocumentPayload>>, ApiError> {
    let documents = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            claims::attachable_documents(db, &reader, &patient_id).map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(documents.into_iter().map(Into::into).collect()))
}

async fn read_claims(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
) -> Result<Json<PatientClaimsPayload>, ApiError> {
    let view = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            claims::patient_claims(db, &reader, &patient_id).map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(PatientClaimsPayload::from(view)))
}

async fn post_claim(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    body: Result<Json<CreateClaimRequest>, JsonRejection>,
) -> Result<Json<ClaimCreatedPayload>, ApiError> {
    let Json(mut body) = body.map_err(|_| ApiError::MalformedBody)?;
    body.document_ids = Some(body.document_ids.unwrap_or_default());
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    if body.procedure_ids.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let user_id = caller.user_id;
    let created = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&patient_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let procedure_ids: Vec<&str> = body.procedure_ids.iter().map(String::as_str).collect();
            let document_ids: Vec<&str> = body
                .document_ids
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(String::as_str)
                .collect();
            claims::create_patient_claim_detail(
                db,
                &request,
                &patient_id,
                &body.coverage_id,
                &procedure_ids,
                &document_ids,
            )
            .map(ClaimCreatedPayload::from)
            .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(created))
}

async fn post_claim_attachments(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<AttachClaimDocumentsRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    if body.document_ids.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let user_id = caller.user_id;
    let attached = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let document_ids: Vec<&str> = body.document_ids.iter().map(String::as_str).collect();
            claims::attach_claim_documents(db, &request, &claim_id, &document_ids)
                .map(|event_id| ClaimEventPayload { event_id })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(attached))
}

async fn post_claim_submit(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<SubmitClaimRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let submitted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::submit_claim_paper_with_override(
                db,
                &request,
                &claim_id,
                body.override_reason.as_deref(),
            )
            .map(|event_id| ClaimEventPayload { event_id })
            .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(submitted))
}

async fn post_claim_reject(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<RejectClaimRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let rejected = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::reject_claim(db, &request, &claim_id, &body.code, &body.text)
                .map(|event_id| ClaimEventPayload { event_id })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rejected))
}

async fn post_claim_deny(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<DenyClaimRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let appeal_due_on = parse_date(&body.appeal_due_on).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let denied = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::deny_claim(
                db,
                &request,
                &claim_id,
                &body.code,
                &body.text,
                appeal_due_on,
            )
            .map(|event_id| ClaimEventPayload { event_id })
            .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(denied))
}

async fn post_claim_close(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<ClaimActionRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let closed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::close_claim(db, &request, &claim_id)
                .map(|event_id| ClaimEventPayload { event_id })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(closed))
}

async fn post_claim_discard(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<ClaimActionRequest>, JsonRejection>,
) -> Result<Json<ClaimEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let discarded = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::discard_claim(db, &request, &claim_id)
                .map(|event_id| ClaimEventPayload { event_id })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(discarded))
}

async fn post_claim_replace(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<ClaimActionRequest>, JsonRejection>,
) -> Result<Json<ClaimCreatedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let replaced = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::replace_claim(db, &request, &claim_id)
                .map(|claim_id| ClaimCreatedPayload {
                    claim_id,
                    predetermination_id: None,
                    predetermination_number: None,
                    predetermination_warnings: None,
                })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(replaced))
}

fn eob_payment(body: &PostEobRequest) -> Result<EobPayment<'_>, ApiError> {
    match (body.method, body.from_receipt_id.as_deref()) {
        (Some(InsurerMethodPayload::Check), None) => {
            Ok(EobPayment::NewReceipt(InsurerPaymentMethod::Check))
        }
        (Some(InsurerMethodPayload::Eft), None) => {
            Ok(EobPayment::NewReceipt(InsurerPaymentMethod::Eft))
        }
        (None, Some(receipt_id)) => Ok(EobPayment::HeldReceipt(receipt_id)),
        (Some(_), Some(_)) => Err(refusal(
            "held_payment_keeps_its_method",
            "A held payment keeps its own method, so leave the method out.",
        )),
        (None, None) => Err(ApiError::MalformedBody),
    }
}

async fn post_claim_eob(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<PostEobRequest>, JsonRejection>,
) -> Result<Json<EobPostedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let posted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let reasons: Vec<Vec<&str>> = body
                .lines
                .iter()
                .map(|line| {
                    line.reason_codes
                        .iter()
                        .flatten()
                        .map(String::as_str)
                        .collect()
                })
                .collect();
            let lines: Vec<EobLine> = body
                .lines
                .iter()
                .zip(&reasons)
                .map(|(line, reasons)| EobLine {
                    procedure_id: &line.procedure_id,
                    allowed_cents: line.allowed_cents,
                    write_off_cents: line.write_off_cents,
                    insurer_cents: line.paid_cents,
                    patient_cents: line.patient_cents,
                    open_cents: line.open_cents.unwrap_or(0),
                    reason_codes: reasons,
                })
                .collect();
            let payment = eob_payment(&body)?;
            claims::post_eob_with_override(
                db,
                &request,
                &NewEob {
                    claim_id: &claim_id,
                    office_id: &body.office_id,
                    payment,
                    lines: &lines,
                },
                body.confirmed_displaced_cents,
                body.balance_billing_override.as_deref(),
            )
            .map(EobPostedPayload::from)
            .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(posted))
}

async fn post_claim_unpost_payment(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<UnpostPaymentRequest>, JsonRejection>,
) -> Result<Json<UnpostedPaymentPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let unposted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            claims::unpost_carrier_payment(db, &request, &claim_id, &body.reason)
                .map(|entry_id| UnpostedPaymentPayload { entry_id })
                .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(unposted))
}

async fn post_claim_recoupment(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(claim_id): Path<String>,
    body: Result<Json<RecoupmentRequest>, JsonRejection>,
) -> Result<Json<RecoupmentPostedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let posted = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&claim_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let method = match body.method {
                InsurerMethodPayload::Check => InsurerPaymentMethod::Check,
                InsurerMethodPayload::Eft => InsurerPaymentMethod::Eft,
            };
            claims::post_recoupment(
                db,
                &request,
                &NewRecoupment {
                    claim_id: &claim_id,
                    procedure_id: &body.procedure_id,
                    amount_cents: body.amount_cents,
                    method,
                    reason_code: body.reason_code.as_deref(),
                    reason: &body.reason,
                },
            )
            .map(RecoupmentPostedPayload::from)
            .map_err(claim_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(posted))
}

fn import_failure(failure: ImportError) -> ApiError {
    match failure {
        ImportError::Command(failure) => claim_failure(failure),
        ImportError::Remittance(failure) => {
            let code = match &failure {
                RemittanceError::NotX12 => "remittance_not_x12",
                RemittanceError::NotAnRemittance { .. } => "remittance_not_835",
                RemittanceError::TestFile => "remittance_test_file",
                RemittanceError::WrongVersion => "remittance_wrong_version",
                RemittanceError::Damaged => "remittance_damaged",
                RemittanceError::DoesNotBalance { .. } => "remittance_does_not_balance",
            };
            ApiError::Refused {
                code,
                message: failure.to_string(),
                visit: None,
            }
        }
    }
}

async fn post_remittance(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<ImportRemittanceRequest>, JsonRejection>,
) -> Result<Json<ImportedRemittancesPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let imported = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            remittance_import::import_remittance(db, &reader, &body.text).map_err(import_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(imported.into()))
}
