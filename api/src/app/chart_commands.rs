use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::chart_events;
use prakari::chart_state::{self};
use prakari::clinical::{self};
use prakari::clinical_corrections::{self};
use prakari::commands::{self, CommandError, CommandRequest};
use prakari::db::Db;
use prakari::documents::{self, NewDocument};
use prakari::history::{self, AllergyAction, EntryDetails, HistoryAction};
use prakari::lab_cases::{self, NewLabCase};
use prakari::notes::{self, NewRevision, NoteSignature, RevisionDetails};
use prakari::payloads::{
    ClinicalStreamPayload, CoreCommandPayload, HistoryKindPayload, PerioEntryPayload,
};
use prakari::perio::{self};
use prakari::permissions::{Access, Permission};
use prakari::plans;
use prakari::sha256::sha256_hex;

use super::chart_refusals::{chart_command_failure, undo_failure};
use super::{ApiError, AppState, Authenticated, refusal};
use crate::payload::{self, ChartCommandRequest, ChartCommandResult, PerioWrittenPayload};

const RECORD_FINDING: &str = "record_finding";
const SAVE_PLAN_VERSION: &str = "save_plan_version";
const COMPLETE_PROCEDURE: &str = "complete_procedure";
const RECORD_PERIO_EXAM: &str = "record_perio_exam";
const STAGE_PERIO_EXAM: &str = "stage_perio_exam";
const FINISH_PERIO_EXAM: &str = "finish_perio_exam";
const RECORD_BONE_LOSS: &str = "record_bone_loss";
const REVISE_MISSING_REASON: &str = "revise_missing_reason";
const CARRY_FORWARD_PERIO_EXAM: &str = "carry_forward_perio_exam";
const REVISE_PERIO_EXAM: &str = "revise_perio_exam";
const RECORD_PERIO_READINGS: &str = "record_perio_readings";
const ADD_PERIO_READINGS: &str = "add_perio_readings";
const RECORD_ALLERGY: &str = "record_allergy";
const RECORD_MEDICATION: &str = "record_medication";
const RECORD_PROBLEM: &str = "record_problem";
const RECORD_RISK_FLAG: &str = "record_risk_flag";
const RECORD_VITAL_SIGN: &str = "record_vital_sign";
const PREMED_TAKEN: &str = "premed_taken";
const REVIEW_HISTORY: &str = "review_history";
const ACKNOWLEDGE_HISTORY: &str = "acknowledge_history";
const SEND_LAB_CASE: &str = "send_lab_case";
const ADVANCE_LAB_CASE: &str = "advance_lab_case";
const RECEIVE_LAB_CASE: &str = "receive_lab_case";
const RECORD_LAB_INVOICE: &str = "record_lab_invoice";
const LINK_LAB_CASE_VISIT: &str = "link_lab_case_visit";
const UNDO: &str = "undo";
const ENTER_IN_ERROR: &str = "enter_in_error";
const REVISE_PROCEDURE: &str = "revise_procedure";
const SET_SHOW_PRIMARY_TEETH: &str = "set_show_primary_teeth";
const UNDO_SHOW_PRIMARY_TEETH: &str = "undo_show_primary_teeth";
const ADD_NOTE_REVISION: &str = "add_note_revision";
const SIGN_NOTE: &str = "sign_note";
const ACCEPT_PLAN_ITEM: &str = "accept_plan_item";
const DECLINE_PLAN_ITEM: &str = "decline_plan_item";
const SET_PLAN_ITEM_REFERRED: &str = "set_plan_item_referred";
const SET_PLAN_PHASE_TARGET: &str = "set_plan_phase_target";
const LINK_PLAN_ALTERNATIVES: &str = "link_plan_alternatives";
const QUICK_LINE_PLAN_LABEL: &str = "Quick line plan";

fn operation_of(command: &CoreCommandPayload) -> &'static str {
    match command {
        CoreCommandPayload::RecordFinding { .. } => RECORD_FINDING,
        CoreCommandPayload::PlanItems { .. } => SAVE_PLAN_VERSION,
        CoreCommandPayload::RecordCompletedProcedure { .. }
        | CoreCommandPayload::CompleteProcedure { .. } => COMPLETE_PROCEDURE,
        CoreCommandPayload::RecordPerioExam { .. } => RECORD_PERIO_EXAM,
        CoreCommandPayload::RecordPerioReadings { .. } => RECORD_PERIO_READINGS,
        CoreCommandPayload::AddPerioReadings { .. } => ADD_PERIO_READINGS,
        CoreCommandPayload::StagePerioExam { .. } => STAGE_PERIO_EXAM,
        CoreCommandPayload::FinishPerioExam { .. } => FINISH_PERIO_EXAM,
        CoreCommandPayload::RecordBoneLoss { .. } => RECORD_BONE_LOSS,
        CoreCommandPayload::ReviseMissingReason { .. } => REVISE_MISSING_REASON,
        CoreCommandPayload::CarryForwardPerioExam { .. } => CARRY_FORWARD_PERIO_EXAM,
        CoreCommandPayload::RevisePerioExam { .. } => REVISE_PERIO_EXAM,
        CoreCommandPayload::Undo { .. } => UNDO,
        CoreCommandPayload::EnterInError { .. } => ENTER_IN_ERROR,
        CoreCommandPayload::ReviseProcedure { .. } => REVISE_PROCEDURE,
        CoreCommandPayload::SetShowPrimaryTeeth { .. } => SET_SHOW_PRIMARY_TEETH,
        CoreCommandPayload::UndoShowPrimaryTeeth { .. } => UNDO_SHOW_PRIMARY_TEETH,
        CoreCommandPayload::RecordHistory { kind, .. }
        | CoreCommandPayload::ReviseHistory { kind, .. }
        | CoreCommandPayload::HistoryEnteredInError { kind, .. }
        | CoreCommandPayload::HistoryInactivated { kind, .. } => history_operation(*kind),
        CoreCommandPayload::PremedTaken { .. } => PREMED_TAKEN,
        CoreCommandPayload::NoKnownAllergies { .. } => RECORD_ALLERGY,
        CoreCommandPayload::ReviewHistory { .. } => REVIEW_HISTORY,
        CoreCommandPayload::AcknowledgeHistory { .. } => ACKNOWLEDGE_HISTORY,
        CoreCommandPayload::AddNoteRevision { .. } => ADD_NOTE_REVISION,
        CoreCommandPayload::SignNote { .. } => SIGN_NOTE,
        CoreCommandPayload::AcceptPlanItem { .. } => ACCEPT_PLAN_ITEM,
        CoreCommandPayload::DeclinePlanItem { .. } => DECLINE_PLAN_ITEM,
        CoreCommandPayload::SetPlanItemReferred { .. } => SET_PLAN_ITEM_REFERRED,
        CoreCommandPayload::SetPlanPhaseTarget { .. } => SET_PLAN_PHASE_TARGET,
        CoreCommandPayload::LinkPlanAlternatives { .. } => LINK_PLAN_ALTERNATIVES,
        CoreCommandPayload::SendLabCase { .. } => SEND_LAB_CASE,
        CoreCommandPayload::AdvanceLabCase { .. } => ADVANCE_LAB_CASE,
        CoreCommandPayload::ReceiveLabCase { .. } => RECEIVE_LAB_CASE,
        CoreCommandPayload::RecordLabInvoice { .. } => RECORD_LAB_INVOICE,
        CoreCommandPayload::LinkLabCaseVisit { .. } => LINK_LAB_CASE_VISIT,
        CoreCommandPayload::RegisterDocument { .. } => documents::REGISTER_DOCUMENT,
    }
}

fn history_operation(kind: HistoryKindPayload) -> &'static str {
    match kind {
        HistoryKindPayload::Allergy => RECORD_ALLERGY,
        HistoryKindPayload::Medication => RECORD_MEDICATION,
        HistoryKindPayload::Problem => RECORD_PROBLEM,
        HistoryKindPayload::RiskFlag => RECORD_RISK_FLAG,
        HistoryKindPayload::VitalSign => RECORD_VITAL_SIGN,
    }
}

fn is_history_command(command: &CoreCommandPayload) -> bool {
    matches!(
        command,
        CoreCommandPayload::RecordHistory { .. }
            | CoreCommandPayload::ReviseHistory { .. }
            | CoreCommandPayload::HistoryEnteredInError { .. }
            | CoreCommandPayload::HistoryInactivated { .. }
            | CoreCommandPayload::PremedTaken { .. }
            | CoreCommandPayload::NoKnownAllergies { .. }
            | CoreCommandPayload::ReviewHistory { .. }
            | CoreCommandPayload::AcknowledgeHistory { .. }
    )
}

fn run_history_action(
    db: &Db,
    request: &CommandRequest,
    kind: HistoryKindPayload,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    match kind {
        HistoryKindPayload::Allergy => {
            history::record_allergy(db, request, &AllergyAction::Entry(*action))
        }
        HistoryKindPayload::Medication => history::record_medication(db, request, action),
        HistoryKindPayload::Problem => history::record_problem(db, request, action),
        HistoryKindPayload::RiskFlag => history::record_risk_flag(db, request, action),
        HistoryKindPayload::VitalSign => history::record_vital_sign(db, request, action),
    }
}

const CHART_MISMATCH_MESSAGE: &str =
    "This entry belongs to another chart. Open that chart to change it.";

fn require_same_chart(route_chart_id: &str, named_chart_id: &str) -> Result<(), ApiError> {
    if route_chart_id == named_chart_id {
        Ok(())
    } else {
        Err(refusal("chart_mismatch", CHART_MISMATCH_MESSAGE))
    }
}

fn require_chart_match(
    db: &Db,
    chart_id: &str,
    command: &CoreCommandPayload,
) -> Result<(), ApiError> {
    match command {
        CoreCommandPayload::RecordFinding { input } => {
            require_same_chart(chart_id, &input.chart_id)
        }
        CoreCommandPayload::RecordCompletedProcedure { input }
        | CoreCommandPayload::CompleteProcedure { input } => {
            require_same_chart(chart_id, &input.chart_id)
        }
        CoreCommandPayload::RecordPerioExam { input }
        | CoreCommandPayload::RecordPerioReadings { input } => {
            require_same_chart(chart_id, &input.chart_id)
        }
        CoreCommandPayload::CarryForwardPerioExam { input } => {
            require_same_chart(chart_id, &input.chart_id)
        }
        CoreCommandPayload::AddPerioReadings { exam_id, .. }
        | CoreCommandPayload::RevisePerioExam { exam_id, .. }
        | CoreCommandPayload::StagePerioExam { exam_id, .. }
        | CoreCommandPayload::FinishPerioExam { exam_id, .. }
        | CoreCommandPayload::RecordBoneLoss { exam_id, .. } => {
            if let Some(owner) = perio::exam_chart(db, exam_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::EnterInError { stream, .. } => {
            let owner = match stream {
                ClinicalStreamPayload::Procedure(id) => clinical::procedure_chart(db, id),
                ClinicalStreamPayload::Finding(id) => clinical::finding_chart(db, id),
                ClinicalStreamPayload::PerioExam(id) => perio::exam_chart(db, id),
            };
            if let Some(owner) = owner
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::ReviseMissingReason {
            finding_id,
            procedure_id,
            ..
        } => {
            let finding_owner = finding_id
                .as_deref()
                .map(|id| clinical::finding_chart(db, id))
                .transpose()
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
                .flatten();
            let procedure_owner = procedure_id
                .as_deref()
                .map(|id| clinical::procedure_chart(db, id))
                .transpose()
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
                .flatten();
            for owner in finding_owner.iter().chain(procedure_owner.iter()) {
                require_same_chart(chart_id, owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::ReviseProcedure { procedure_id, .. } => {
            if let Some(owner) = clinical::procedure_chart(db, procedure_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::Undo {
            undone_command_id, ..
        } => {
            let charts = chart_events::charts_touched_by(db, undone_command_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?;
            if charts.iter().any(|owner| owner != chart_id) {
                Err(refusal("chart_mismatch", CHART_MISMATCH_MESSAGE))
            } else {
                Ok(())
            }
        }
        CoreCommandPayload::ReviseHistory { kind, id, .. }
        | CoreCommandPayload::HistoryEnteredInError { kind, id, .. }
        | CoreCommandPayload::HistoryInactivated { kind, id, .. } => {
            if let Some(owner) = history::entry_chart(db, kind.as_core(), id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::PlanItems { .. }
        | CoreCommandPayload::SetPlanPhaseTarget { .. }
        | CoreCommandPayload::SetShowPrimaryTeeth { .. }
        | CoreCommandPayload::RecordHistory { .. }
        | CoreCommandPayload::PremedTaken { .. }
        | CoreCommandPayload::NoKnownAllergies { .. }
        | CoreCommandPayload::ReviewHistory { .. }
        | CoreCommandPayload::AcknowledgeHistory { .. } => Ok(()),
        CoreCommandPayload::UndoShowPrimaryTeeth { undone_command_id } => {
            match chart_state::chart_of_show_primary_command(db, undone_command_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                Some(owner) => require_same_chart(chart_id, &owner),
                None => Ok(()),
            }
        }
        CoreCommandPayload::AddNoteRevision {
            note_id: Some(note_id),
            ..
        }
        | CoreCommandPayload::SignNote { note_id, .. } => {
            if let Some(owner) = notes::note_chart(db, note_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::AddNoteRevision { note_id: None, .. } => Ok(()),
        CoreCommandPayload::AcceptPlanItem { plan_item_id, .. }
        | CoreCommandPayload::DeclinePlanItem { plan_item_id, .. }
        | CoreCommandPayload::SetPlanItemReferred { plan_item_id, .. } => {
            if let Some(owner) = plans::plan_item_chart(db, plan_item_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::LinkPlanAlternatives { item_ids, .. } => {
            for plan_item_id in item_ids {
                if let Some(owner) = plans::plan_item_chart(db, plan_item_id)
                    .map_err(CommandError::from)
                    .map_err(chart_command_failure)?
                {
                    require_same_chart(chart_id, &owner)?;
                }
            }
            Ok(())
        }
        CoreCommandPayload::SendLabCase { plan_item_ids, .. } => {
            for plan_item_id in plan_item_ids {
                if let Some(owner) = lab_cases::plan_item_chart(db, plan_item_id)
                    .map_err(CommandError::from)
                    .map_err(chart_command_failure)?
                {
                    require_same_chart(chart_id, &owner)?;
                }
            }
            Ok(())
        }
        CoreCommandPayload::AdvanceLabCase { lab_case_id, .. }
        | CoreCommandPayload::ReceiveLabCase { lab_case_id }
        | CoreCommandPayload::RecordLabInvoice { lab_case_id, .. }
        | CoreCommandPayload::LinkLabCaseVisit { lab_case_id, .. } => {
            if let Some(owner) = lab_cases::lab_case_chart(db, lab_case_id)
                .map_err(CommandError::from)
                .map_err(chart_command_failure)?
            {
                require_same_chart(chart_id, &owner)?;
            }
            Ok(())
        }
        CoreCommandPayload::RegisterDocument { .. } => Ok(()),
    }
}

fn named_row_gate(command: &CoreCommandPayload) -> Option<Access<'static>> {
    let permission = match command {
        CoreCommandPayload::Undo { .. }
        | CoreCommandPayload::EnterInError { .. }
        | CoreCommandPayload::RevisePerioExam { .. }
        | CoreCommandPayload::ReviseMissingReason { .. }
        | CoreCommandPayload::ReviseProcedure { .. } => Permission::ChartCorrectOwn,
        CoreCommandPayload::AddPerioReadings { .. }
        | CoreCommandPayload::StagePerioExam { .. }
        | CoreCommandPayload::FinishPerioExam { .. }
        | CoreCommandPayload::RecordBoneLoss { .. }
        | CoreCommandPayload::ReviseHistory { .. }
        | CoreCommandPayload::HistoryEnteredInError { .. }
        | CoreCommandPayload::HistoryInactivated { .. }
        | CoreCommandPayload::UndoShowPrimaryTeeth { .. }
        | CoreCommandPayload::SendLabCase { .. }
        | CoreCommandPayload::AdvanceLabCase { .. }
        | CoreCommandPayload::ReceiveLabCase { .. }
        | CoreCommandPayload::RecordLabInvoice { .. }
        | CoreCommandPayload::LinkLabCaseVisit { .. }
        | CoreCommandPayload::ReviewHistory { .. }
        | CoreCommandPayload::AcknowledgeHistory { .. } => Permission::ChartRecord,
        CoreCommandPayload::AddNoteRevision { .. } => Permission::NoteWrite,
        CoreCommandPayload::SignNote { .. } => Permission::NoteSign,
        CoreCommandPayload::AcceptPlanItem { .. }
        | CoreCommandPayload::DeclinePlanItem { .. }
        | CoreCommandPayload::LinkPlanAlternatives { .. }
        | CoreCommandPayload::SetPlanItemReferred { .. } => Permission::PlanWrite,
        CoreCommandPayload::RecordFinding { .. }
        | CoreCommandPayload::PlanItems { .. }
        | CoreCommandPayload::SetPlanPhaseTarget { .. }
        | CoreCommandPayload::RecordCompletedProcedure { .. }
        | CoreCommandPayload::CompleteProcedure { .. }
        | CoreCommandPayload::RecordPerioExam { .. }
        | CoreCommandPayload::RecordPerioReadings { .. }
        | CoreCommandPayload::CarryForwardPerioExam { .. }
        | CoreCommandPayload::SetShowPrimaryTeeth { .. }
        | CoreCommandPayload::RecordHistory { .. }
        | CoreCommandPayload::PremedTaken { .. }
        | CoreCommandPayload::NoKnownAllergies { .. }
        | CoreCommandPayload::RegisterDocument { .. } => return None,
    };
    Some(Access {
        permission,
        office_id: None,
    })
}

fn gate_chart_command(
    db: &Db,
    chart_id: &str,
    request: &CommandRequest,
    command: &CoreCommandPayload,
) -> Result<(), CommandError> {
    let Some(access) = named_row_gate(command) else {
        return Ok(());
    };
    commands::require_before_chart_lookup(db, operation_of(command), request, access, chart_id)
}

fn entry_hash(commands: &[CoreCommandPayload], chart_id: &str) -> Result<String, ApiError> {
    let canonical = serde_json::to_string(commands).map_err(ApiError::internal)?;
    Ok(sha256_hex(format!("{canonical}\n{chart_id}").as_bytes()))
}

#[derive(Default)]
struct PerioDispatchOutcome {
    sites: Vec<PerioWrittenPayload>,
    exam_id: Option<String>,
}

fn dispatch_chart_command(
    db: &Db,
    chart_id: &str,
    request: &CommandRequest,
    command: &CoreCommandPayload,
    deciding: &[&str],
    perio: &mut PerioDispatchOutcome,
) -> Result<Vec<crate::payload::ChartCommandWarning>, CommandError> {
    match command {
        CoreCommandPayload::RecordFinding { input } => {
            clinical::record_finding(db, request, &input.as_core())?;
            Ok(Vec::new())
        }
        CoreCommandPayload::PlanItems { items } => {
            let items: Vec<_> = items.iter().map(|item| item.as_core()).collect();
            let saved =
                plans::add_chart_plan_items(db, request, chart_id, QUICK_LINE_PLAN_LABEL, &items)?;
            Ok(payload::plan_warnings(&saved))
        }
        CoreCommandPayload::RecordCompletedProcedure { input }
        | CoreCommandPayload::CompleteProcedure { input } => {
            let completed = clinical::complete_procedure(db, request, &input.as_core())?;
            Ok(payload::procedure_warnings(&completed))
        }
        CoreCommandPayload::RecordPerioExam { input } => {
            let entries = PerioEntryPayload::all_as_core(&input.entries);
            perio.exam_id = Some(perio::record_perio_exam(
                db,
                request,
                &input.as_core(&entries),
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::RecordPerioReadings { input } => {
            let entries = PerioEntryPayload::all_as_core(&input.entries);
            let check = perio::PerioRevisionCheck {
                expected_revision: input.expected_revision,
                resolve_conflict: input.resolve_conflict.unwrap_or(false),
            };
            let recording = perio::record_perio_readings_reporting(
                db,
                request,
                &input.as_core(&entries),
                check,
            )?;
            perio.exam_id = Some(recording.exam_id);
            perio
                .sites
                .extend(recording.written.into_iter().map(PerioWrittenPayload::from));
            Ok(Vec::new())
        }
        CoreCommandPayload::CarryForwardPerioExam { input } => {
            perio.exam_id = Some(perio::carry_forward_perio_exam(
                db,
                request,
                &input.as_core(),
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::AddPerioReadings {
            exam_id,
            entries,
            expected_revision,
            resolve_conflict,
        } => {
            let entries = PerioEntryPayload::all_as_core(entries);
            let check = perio::PerioRevisionCheck {
                expected_revision: *expected_revision,
                resolve_conflict: resolve_conflict.unwrap_or(false),
            };
            let recording =
                perio::add_perio_readings_reporting(db, request, exam_id, &entries, check)?;
            perio.exam_id = Some(recording.exam_id);
            perio
                .sites
                .extend(recording.written.into_iter().map(PerioWrittenPayload::from));
            Ok(Vec::new())
        }
        CoreCommandPayload::RevisePerioExam {
            exam_id,
            entries,
            reason,
        } => {
            let entries = PerioEntryPayload::all_as_core(entries);
            perio.exam_id = Some(perio::revise_perio_exam(
                db,
                request,
                &perio::RevisedPerioExam {
                    exam_id,
                    entries: &entries,
                    reason,
                },
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::StagePerioExam {
            exam_id,
            stage,
            grade,
        } => {
            perio.exam_id = Some(perio::stage_perio_exam(
                db,
                request,
                exam_id,
                *stage,
                grade.as_core(),
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::FinishPerioExam {
            exam_id,
            acknowledge_incomplete,
        } => {
            perio.exam_id = Some(perio::finish_perio_exam(
                db,
                request,
                exam_id,
                *acknowledge_incomplete,
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::RecordBoneLoss {
            exam_id,
            bone_loss_pct,
        } => {
            perio.exam_id = Some(perio::record_bone_loss(
                db,
                request,
                exam_id,
                *bone_loss_pct,
            )?);
            Ok(Vec::new())
        }
        CoreCommandPayload::ReviseMissingReason {
            finding_id,
            procedure_id,
            missing_reason,
            reason,
        } => {
            clinical_corrections::revise_missing_reason(
                db,
                request,
                finding_id.as_deref(),
                procedure_id.as_deref(),
                *missing_reason,
                reason,
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::Undo {
            undone_command_id,
            reason,
        } => {
            if plans::command_added_plan_version(db, undone_command_id)
                .map_err(CommandError::from)?
            {
                plans::undo_plan_entry(db, request, undone_command_id, reason)?;
            } else {
                clinical_corrections::undo(db, request, undone_command_id, reason)?;
            }
            Ok(Vec::new())
        }
        CoreCommandPayload::EnterInError { stream, reason } => {
            clinical_corrections::enter_in_error(db, request, stream.as_core(), reason)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::ReviseProcedure {
            procedure_id,
            code,
            target,
            reason,
        } => {
            let warnings = clinical_corrections::revise_procedure_target(
                db,
                request,
                procedure_id,
                code.as_deref(),
                target.as_core(),
                reason,
            )?;
            Ok(payload::anatomy_warnings(&warnings))
        }
        CoreCommandPayload::SetShowPrimaryTeeth { show } => {
            chart_state::set_show_primary_teeth(db, request, chart_id, *show)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::UndoShowPrimaryTeeth { undone_command_id } => {
            chart_state::undo_show_primary_teeth(db, request, undone_command_id)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::RecordHistory {
            kind,
            name,
            detail,
            source,
        } => {
            let action = HistoryAction::Record {
                chart_id,
                details: EntryDetails {
                    name,
                    detail: detail.as_deref(),
                    source: source.as_deref(),
                },
            };
            run_history_action(db, request, *kind, &action)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::ReviseHistory {
            kind,
            id,
            name,
            detail,
            source,
            reason,
        } => {
            let action = HistoryAction::Revise {
                id,
                details: EntryDetails {
                    name,
                    detail: detail.as_deref(),
                    source: source.as_deref(),
                },
                reason,
            };
            run_history_action(db, request, *kind, &action)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::HistoryEnteredInError { kind, id, reason } => {
            let action = HistoryAction::EnteredInError { id, reason };
            run_history_action(db, request, *kind, &action)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::HistoryInactivated { kind, id, reason } => {
            let action = HistoryAction::Inactivated { id, reason };
            run_history_action(db, request, *kind, &action)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::PremedTaken { .. } => {
            history::premed_taken(db, request, chart_id)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::NoKnownAllergies { .. } => {
            history::record_allergy(db, request, &AllergyAction::NoKnownAllergies { chart_id })?;
            Ok(Vec::new())
        }
        CoreCommandPayload::ReviewHistory {
            lists,
            patient_confirmed,
            appointment_id,
        } => {
            let lists = HistoryKindPayload::all_as_core(lists);
            history::review_history(
                db,
                request,
                chart_id,
                &history::ReviewDetails {
                    lists: &lists,
                    patient_confirmed: *patient_confirmed,
                    appointment_id: appointment_id.as_deref(),
                },
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::AcknowledgeHistory {
            signer_name,
            signer_person_id,
            signed_on,
            appointment_id,
            note,
        } => {
            history::acknowledge_history(
                db,
                request,
                chart_id,
                &history::HistoryAcknowledgmentDetails {
                    signer_name,
                    signer_person_id: signer_person_id.as_deref(),
                    signed_on: *signed_on,
                    appointment_id: appointment_id.as_deref(),
                    note: note.as_deref(),
                },
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::AddNoteRevision {
            note_id,
            body,
            appointment_id,
            teeth,
            reason,
        } => {
            let revision = match note_id {
                Some(note_id) => NewRevision::Next { note_id, body },
                None => NewRevision::First { chart_id, body },
            };
            let teeth: Vec<&str> = teeth.iter().flatten().map(String::as_str).collect();
            let details = RevisionDetails {
                appointment_id: appointment_id.as_deref(),
                teeth: &teeth,
                reason: reason.as_deref(),
            };
            notes::add_note_revision(db, request, &revision, &details)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::SignNote {
            note_id,
            revision_hash,
        } => {
            let signature = NoteSignature {
                note_id,
                revision_hash,
            };
            notes::sign_note(db, request, &signature)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::AcceptPlanItem {
            plan_item_id,
            expected_fee_cents,
            expected_patient_cents,
        } => {
            let expected = plans::ExpectedFigures {
                fee_cents: *expected_fee_cents,
                patient_cents: *expected_patient_cents,
            };
            plans::accept_plan_item_deciding(db, request, plan_item_id, &expected, deciding)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::DeclinePlanItem {
            plan_item_id,
            follow_up_on,
            reason,
            expected_fee_cents,
            expected_patient_cents,
        } => {
            let expected = plans::ExpectedFigures {
                fee_cents: *expected_fee_cents,
                patient_cents: *expected_patient_cents,
            };
            plans::decline_plan_item_deciding(
                db,
                request,
                plan_item_id,
                (reason.as_deref(), *follow_up_on),
                &expected,
                deciding,
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::SetPlanItemReferred {
            plan_item_id,
            referred,
        } => {
            plans::set_plan_item_referred(db, request, plan_item_id, *referred)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::SetPlanPhaseTarget { phase, target_on } => {
            plans::set_plan_phase_target(db, request, chart_id, *phase, *target_on)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::LinkPlanAlternatives {
            item_ids,
            longevity_notes,
        } => {
            let item_ids: Vec<&str> = item_ids.iter().map(String::as_str).collect();
            let notes: Vec<Option<&str>> = longevity_notes.iter().map(Option::as_deref).collect();
            plans::link_plan_alternatives(db, request, chart_id, (&item_ids, &notes))?;
            Ok(Vec::new())
        }
        CoreCommandPayload::SendLabCase {
            plan_item_ids,
            lab_id,
            provider_id,
            material,
            shade,
            impression_on,
            impression_method,
            due_on,
            appointment_id,
        } => {
            let lab_case = NewLabCase {
                plan_item_ids,
                lab_id,
                provider_id,
                material,
                shade: shade.as_deref(),
                impression_on: *impression_on,
                impression_method: impression_method.as_core(),
                due_on: *due_on,
                appointment_id: appointment_id.as_deref(),
            };
            lab_cases::send_lab_case(db, request, chart_id, &lab_case)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::AdvanceLabCase { lab_case_id, stage } => {
            lab_cases::advance_lab_case(db, request, chart_id, lab_case_id, stage.as_core())?;
            Ok(Vec::new())
        }
        CoreCommandPayload::ReceiveLabCase { lab_case_id } => {
            lab_cases::receive_lab_case(db, request, chart_id, lab_case_id)?;
            Ok(Vec::new())
        }
        CoreCommandPayload::RecordLabInvoice {
            lab_case_id,
            amount_cents,
            invoice_number,
        } => {
            lab_cases::record_lab_invoice(
                db,
                request,
                chart_id,
                lab_case_id,
                *amount_cents,
                invoice_number.as_deref(),
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::LinkLabCaseVisit {
            lab_case_id,
            appointment_id,
        } => {
            lab_cases::link_lab_case_visit(
                db,
                request,
                chart_id,
                lab_case_id,
                appointment_id.as_deref(),
            )?;
            Ok(Vec::new())
        }
        CoreCommandPayload::RegisterDocument {
            relative_path,
            kind,
            teeth,
            procedure_id,
            provider_id,
            acquired_on,
        } => {
            let teeth: Vec<&str> = teeth.iter().map(String::as_str).collect();
            let document = NewDocument {
                chart_id,
                relative_path,
                kind: kind.as_core(),
                teeth: &teeth,
                procedure_id: procedure_id.as_deref(),
                provider_id: provider_id.as_deref(),
                acquired_on: *acquired_on,
            };
            documents::register_document(db, request, &document)?;
            Ok(Vec::new())
        }
    }
}

fn run_chart_command_with_hash(
    db: &Db,
    chart_id: &str,
    user_id: &str,
    idempotency_key: &str,
    request_hash: &str,
    command: &CoreCommandPayload,
    deciding: &[&str],
) -> Result<ChartCommandResult, CommandError> {
    let request = CommandRequest {
        user_id,
        idempotency_key,
        request_hash,
    };
    let mut perio = PerioDispatchOutcome::default();
    let warnings = dispatch_chart_command(db, chart_id, &request, command, deciding, &mut perio)?;
    let perio_exam_revision = match perio.exam_id.as_deref() {
        Some(exam_id) => Some(perio::exam_revision(db, exam_id).map_err(CommandError::from)?),
        None => None,
    };
    let command_id = commands::stored_command_id(db, operation_of(command), &request)?
        .ok_or_else(commands::missing_command_error)?;
    let undoable = if is_history_command(command) {
        false
    } else if matches!(command, CoreCommandPayload::SetShowPrimaryTeeth { .. }) {
        true
    } else if matches!(
        command,
        CoreCommandPayload::AddNoteRevision { .. }
            | CoreCommandPayload::SignNote { .. }
            | CoreCommandPayload::AcceptPlanItem { .. }
            | CoreCommandPayload::DeclinePlanItem { .. }
            | CoreCommandPayload::SetPlanItemReferred { .. }
            | CoreCommandPayload::SetPlanPhaseTarget { .. }
            | CoreCommandPayload::LinkPlanAlternatives { .. }
            | CoreCommandPayload::SendLabCase { .. }
            | CoreCommandPayload::AdvanceLabCase { .. }
            | CoreCommandPayload::ReceiveLabCase { .. }
            | CoreCommandPayload::RecordLabInvoice { .. }
            | CoreCommandPayload::LinkLabCaseVisit { .. }
            | CoreCommandPayload::RegisterDocument { .. }
    ) {
        false
    } else if matches!(command, CoreCommandPayload::PlanItems { .. }) {
        plans::reader_can_undo_plan_entry(db, user_id, &command_id).map_err(CommandError::from)?
    } else {
        clinical_corrections::reader_can_undo_creating_command(db, user_id, &command_id)
            .map_err(CommandError::from)?
    };
    Ok(ChartCommandResult {
        command_id: command_id.clone(),
        command_ids: vec![command_id],
        undoable,
        warnings,
        perio_sites: perio.sites,
        perio_exam_id: perio.exam_id,
        perio_exam_revision,
    })
}

fn combine_entry(recorded: Vec<ChartCommandResult>) -> Result<ChartCommandResult, ApiError> {
    let mut recorded = recorded.into_iter();
    let Some(first) = recorded.next() else {
        return Err(ApiError::MalformedBody);
    };
    let command_id = first.command_id;
    let mut command_ids = vec![command_id.clone()];
    let mut warnings = first.warnings;
    let mut perio_sites = first.perio_sites;
    let mut perio_exam_id = first.perio_exam_id;
    let mut perio_exam_revision = first.perio_exam_revision;
    let mut undoable = first.undoable;
    for result in recorded {
        undoable &= result.undoable;
        command_ids.push(result.command_id);
        warnings.extend(result.warnings);
        perio_sites.extend(result.perio_sites);
        if result.perio_exam_id.is_some() {
            perio_exam_id = result.perio_exam_id;
            perio_exam_revision = result.perio_exam_revision;
        }
    }
    Ok(ChartCommandResult {
        command_id,
        command_ids,
        undoable,
        warnings,
        perio_sites,
        perio_exam_id,
        perio_exam_revision,
    })
}

fn decided_plan_items(commands: &[CoreCommandPayload]) -> Vec<&str> {
    commands
        .iter()
        .filter_map(|command| match command {
            CoreCommandPayload::AcceptPlanItem { plan_item_id, .. }
            | CoreCommandPayload::DeclinePlanItem { plan_item_id, .. } => {
                Some(plan_item_id.as_str())
            }
            _ => None,
        })
        .collect()
}

fn refuse_undecidable_items(
    db: &Db,
    commands: &[CoreCommandPayload],
) -> Result<(), (&'static str, CommandError)> {
    for command in commands {
        let (plan_item_id, accepting) = match command {
            CoreCommandPayload::AcceptPlanItem { plan_item_id, .. } => (plan_item_id, true),
            CoreCommandPayload::DeclinePlanItem { plan_item_id, .. } => (plan_item_id, false),
            _ => continue,
        };
        plans::refuse_undecidable_item(db, plan_item_id, accepting)
            .map_err(|failure| (operation_of(command), failure))?;
    }
    Ok(())
}

fn run_chart_entry(
    db: &Db,
    chart_id: &str,
    user_id: &str,
    idempotency_key: &str,
    commands: &[CoreCommandPayload],
) -> Result<ChartCommandResult, ApiError> {
    if commands.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let request_hash = entry_hash(commands, chart_id)?;
    let deciding = decided_plan_items(commands);
    let gate_request = CommandRequest {
        user_id,
        idempotency_key,
        request_hash: &request_hash,
    };
    for command in commands {
        gate_chart_command(db, chart_id, &gate_request, command).map_err(chart_command_failure)?;
    }
    for command in commands {
        require_chart_match(db, chart_id, command)?;
    }
    if commands.len() == 1 {
        let key = format!("{idempotency_key}:0");
        return run_chart_command_with_hash(
            db,
            chart_id,
            user_id,
            &key,
            &request_hash,
            &commands[0],
            &deciding,
        )
        .map_err(|failure| undo_failure(db, &commands[0], failure));
    }
    let request = CommandRequest {
        user_id,
        idempotency_key,
        request_hash: &request_hash,
    };
    let recorded = commands::run_chart_entry(db, &request, chart_id, |db| {
        refuse_undecidable_items(db, commands)?;
        commands
            .iter()
            .enumerate()
            .map(|(index, command)| {
                let key = format!("{idempotency_key}:{index}");
                run_chart_command_with_hash(
                    db,
                    chart_id,
                    user_id,
                    &key,
                    &request_hash,
                    command,
                    &deciding,
                )
                .map_err(|failure| (operation_of(command), failure))
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .map_err(chart_command_failure)?;
    combine_entry(recorded)
}

pub(super) async fn post_chart_command(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    body: Result<Json<ChartCommandRequest>, JsonRejection>,
) -> Result<Json<ChartCommandResult>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let idempotency_key = body.idempotency_key;
    let commands = body.commands;
    let result = app
        .store
        .call(move |db| run_chart_entry(db, &chart_id, &user_id, &idempotency_key, &commands))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(result))
}
