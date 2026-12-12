use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::types::Type;
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, NewEvent, StreamType};
use crate::clinical::{
    AnatomicalTargetInput, ClinicalError, Reference, TargetProjection, patient_of_chart,
    procedure_chart, require_alloy_on_metal, require_reference, require_valid_region,
    writable_chart,
};
use crate::clinical_corrections;
use crate::code_anatomy::{self, CodeAnatomyWarning};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::coverage::{self, NewEstimate};
use crate::dates::{date_text, parse_local_datetime};
use crate::db::Db;
use crate::domain_events::{self, DomainEventType, NewDomainEvent};
use crate::fee_catalog::{self, NO_PROVIDER};
use crate::finding_types::{AlloyGrade, Material};
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Original, Permission};
use crate::procedure_codes;
use crate::visit_state::{AppointmentStatus, covers_day};

const SAVE_PLAN_VERSION: &str = "save_plan_version";
const UNDO: &str = "undo";
const ACCEPT_PLAN_ITEM: &str = "accept_plan_item";
const DECLINE_PLAN_ITEM: &str = "decline_plan_item";
const SET_PLAN_ITEM_REFERRED: &str = "set_plan_item_referred";
const SET_PLAN_PHASE_TARGET: &str = "set_plan_phase_target";
const LINK_PLAN_ALTERNATIVES: &str = "link_plan_alternatives";
const ATTACH_TO_APPOINTMENT: &str = "attach_to_appointment";
const LINK_PROCEDURE_TO_VISIT: &str = "link_procedure_to_visit";
const STORED_PLAN: &str = "stored_plan";
const REPLAY_PLAN: &str = "replay_plan";
const LATEST_PLAN_VERSION: &str = "latest_plan_version_id";
const OPEN_PLANNED_ITEMS: &str = "open_planned_items";
const PLAN_TABLE: &str = "treatment_plan";
const PLAN_VERSION_TABLE: &str = "treatment_plan_version";
const PLAN_ITEM_TABLE: &str = "treatment_plan_item";
const APPOINTMENT_ITEM_TABLE: &str = "appointment_item";
pub(crate) const VERSION_CREATED_EVENT: &str = "version_created";
pub(crate) const VERSION_UNDONE_EVENT: &str = "version_undone";
pub(crate) const ITEM_ADDED_EVENT: &str = "item_added";
pub(crate) const ITEM_ACCEPTED_EVENT: &str = "item_accepted";
pub(crate) const ITEM_DECLINED_EVENT: &str = "item_declined";
pub(crate) const ITEM_REFERRED_SET_EVENT: &str = "item_referred_set";
pub(crate) const PHASE_TARGETED_EVENT: &str = "phase_targeted";
pub(crate) const ALTERNATIVES_LINKED_EVENT: &str = "alternatives_linked";
pub(crate) const CHOSE_ANOTHER_OPTION: &str = "Chose another option";
pub(crate) const ANOTHER_OPTION_DONE: &str = "Another option was done";
pub(crate) const PLAN_ITEM_OWNER_COLUMN: &str = "plan_item_id";
const FIRST_VERSION_NUMBER: i64 = 1;
const SCHEMA_VERSION: i64 = 1;
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const WRITE_PLANS: Access = Access {
    permission: Permission::PlanWrite,
    office_id: None,
};
const CORRECT_CHART: Access = Access {
    permission: Permission::ChartCorrectOwn,
    office_id: None,
};

pub(crate) const PROPOSED_STATUS: &str = PlanItemState::Proposed.as_str();
pub(crate) const ACCEPTED_STATUS: &str = PlanItemState::Accepted.as_str();

pub(crate) fn is_open_plan_item(completed: bool, status: &str, referred: bool) -> bool {
    !completed && !referred && status != PlanItemState::Declined.as_str()
}

pub use prakari_rules::plan_lifecycle::{
    PlanItemAction, PlanItemContext, PlanItemEvent, PlanItemState, PlanRefusal, PlanVersionContext,
    PlanVersionEvent, PlanVersionState, QUIET_VERSION, allowed_actions, allowed_version_actions,
    referral_guard, transition, transition_version,
};

fn clinical_refusal(refusal: PlanRefusal) -> ClinicalError {
    match refusal {
        PlanRefusal::ItemNotAcceptable => ClinicalError::PlanItemNotAcceptable,
        PlanRefusal::ItemNotDeclinable => ClinicalError::PlanItemNotDeclinable,
        PlanRefusal::VersionSuperseded => ClinicalError::PlanVersionSuperseded,
        PlanRefusal::ItemAlreadyCompleted => ClinicalError::PlanItemAlreadyCompleted,
        PlanRefusal::VersionNotSupersedable => ClinicalError::PlanVersionNotSupersedable,
        PlanRefusal::VersionNotRestorable => ClinicalError::PlanVersionNotSupersedable,
        PlanRefusal::VersionNotUndoable => ClinicalError::StreamChangedAfterCommand,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanTarget<'a> {
    NewPlan { chart_id: &'a str },
    ExistingPlan { plan_id: &'a str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedItem<'a> {
    pub procedure_code_id: &'a str,
    pub phase: i64,
    pub target: Option<AnatomicalTargetInput<'a>>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanWarning {
    CodeAnatomy(CodeAnatomyWarning),
    RetiredCode {
        retired_in: i32,
        replacement_code_ids: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItemWarning {
    pub item_index: usize,
    pub warning: PlanWarning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPlanVersion {
    pub version_id: String,
    pub warnings: Vec<PlanItemWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPlannedItem {
    pub plan_item_id: String,
    pub procedure_code_id: String,
    pub label: String,
    pub phase: i64,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub numbering_system: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanVersion<'a> {
    pub plan: PlanTarget<'a>,
    pub label: &'a str,
    pub items: &'a [PlannedItem<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppointmentItem<'a> {
    PlanItem(&'a str),
    Procedure(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attachment<'a> {
    pub appointment_id: &'a str,
    pub item: AppointmentItem<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceProjection {
    pub decision: String,
    pub reason: Option<String>,
    pub follow_up_on: Option<String>,
    pub estimate_id: Option<String>,
    pub last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItemProjection {
    pub id: String,
    pub procedure_code_id: String,
    pub phase: i64,
    pub status: String,
    pub material: Option<String>,
    pub alloy: Option<String>,
    pub referred: bool,
    pub alternative_to: Option<String>,
    pub longevity_note: Option<String>,
    pub last_event_id: String,
    pub acceptances: Vec<AcceptanceProjection>,
    pub targets: Vec<TargetProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanVersionProjection {
    pub id: String,
    pub version_number: i64,
    pub label: String,
    pub status: String,
    pub last_event_id: String,
    pub items: Vec<PlanItemProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseProjection {
    pub phase: i64,
    pub target_on: String,
    pub last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanProjection {
    pub id: String,
    pub chart_id: String,
    pub last_event_id: String,
    pub versions: Vec<PlanVersionProjection>,
    pub phases: Vec<PhaseProjection>,
}

pub fn save_plan_version(
    db: &Db,
    request: &CommandRequest,
    version: &PlanVersion,
) -> Result<SavedPlanVersion, CommandError> {
    let chart_id = match version.plan {
        PlanTarget::NewPlan { chart_id } => Some(chart_id.to_string()),
        PlanTarget::ExistingPlan { plan_id } => plan_chart(db, plan_id)?,
    };
    let patient_id = match &chart_id {
        Some(chart_id) => patient_of_chart(db, chart_id)?,
        None => None,
    };
    let version_id = commands::run_refusable(
        db,
        SAVE_PLAN_VERSION,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| write_version(db, request, version, command_id),
    )?;
    Ok(SavedPlanVersion {
        version_id,
        warnings: item_warnings(db, version.items)?,
    })
}

pub fn add_chart_plan_items(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    label: &str,
    items: &[PlannedItem],
) -> Result<SavedPlanVersion, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    let version_id = commands::run_refusable(
        db,
        SAVE_PLAN_VERSION,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| write_chart_plan_items(db, request, chart_id, label, items, command_id),
    )?;
    Ok(SavedPlanVersion {
        version_id,
        warnings: item_warnings(db, items)?,
    })
}

pub fn undo_plan_entry(
    db: &Db,
    request: &CommandRequest,
    undone_command_id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    let patient_id =
        chart_events::patient_charted_by(db, undone_command_id, &[StreamType::TreatmentPlan])?;
    commands::run_on_original(
        db,
        UNDO,
        request,
        &[CORRECT_CHART],
        Original::ChartCommand(undone_command_id),
        patient_id.as_deref(),
        |db, command_id| write_plan_undo(db, request, undone_command_id, reason, command_id),
    )
}

pub fn reader_can_undo_plan_entry(
    db: &Db,
    reader_id: &str,
    command_id: &str,
) -> Result<bool, ClinicalError> {
    Ok(plan_undo_screen(db, reader_id, command_id)?.is_ok())
}

pub fn command_added_plan_version(db: &Db, command_id: &str) -> rusqlite::Result<bool> {
    chart_events::plan::command_has_event(db, command_id, VERSION_CREATED_EVENT)
}

pub fn latest_plan_version_id(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Option<String>, CommandError> {
    commands::read(
        db,
        reader,
        LATEST_PLAN_VERSION,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| {
            chart_events::plan::latest_current_version_id(
                db,
                chart_id,
                PlanVersionState::Current.as_str(),
            )
        },
    )
}

pub fn open_planned_items(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<OpenPlannedItem>, CommandError> {
    commands::read(
        db,
        reader,
        OPEN_PLANNED_ITEMS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| load_open_items(db, chart_id),
    )
}

fn load_open_items(db: &Db, chart_id: &str) -> Result<Vec<OpenPlannedItem>, ClinicalError> {
    if patient_of_chart(db, chart_id)?.is_none() {
        return Err(ClinicalError::UnknownChart);
    }
    let Some(version_id) = chart_events::plan::latest_version_id(db, chart_id)? else {
        return Ok(Vec::new());
    };
    let version_status = chart_events::plan::version_status(db, &version_id)?;
    let version_current = parsed_version_state(version_status)? == PlanVersionState::Current;
    let rows = chart_events::plan::version_items(db, &version_id)?
        .into_iter()
        .map(|row| {
            Ok((
                row.id,
                row.procedure_code_id,
                row.label,
                row.phase,
                parsed_text(4, row.material, Material::parse)?,
                parsed_text(5, row.alloy, AlloyGrade::parse)?,
                row.status,
                row.referred,
            ))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut open = Vec::new();
    for (id, procedure_code_id, label, phase, material, alloy, status, referred) in rows {
        let live = chart_events::procedure::plan_item_has_live_procedure(db, &id)?;
        let specialist_completed =
            crate::referrals::plan_item_specialist_completed(db, &id)?.is_some();
        let state = parsed_item_state(status)?;
        let ctx = PlanItemContext {
            version_current,
            live_procedure_linked: live || specialist_completed,
        };
        if !allowed_actions(state, &ctx, referred).contains(&PlanItemAction::Complete) {
            continue;
        }
        let target = chart_events::plan::item_targets(db, &id)?
            .into_iter()
            .next();
        let (numbering_system, tooth, surfaces, region_kind, region) = match target {
            Some(target) => (
                target.numbering_system,
                target.tooth,
                target.surfaces,
                target.region_kind,
                target.region,
            ),
            None => (None, None, None, None, None),
        };
        open.push(OpenPlannedItem {
            plan_item_id: id,
            procedure_code_id,
            label,
            phase,
            material,
            alloy,
            numbering_system,
            tooth,
            surfaces,
            region_kind,
            region,
        });
    }
    Ok(open)
}

fn item_warnings(db: &Db, items: &[PlannedItem]) -> rusqlite::Result<Vec<PlanItemWarning>> {
    let mut warnings = Vec::new();
    for (item_index, item) in items.iter().enumerate() {
        for warning in code_anatomy::check(db, item.procedure_code_id, item.target.as_ref())? {
            warnings.push(PlanItemWarning {
                item_index,
                warning: PlanWarning::CodeAnatomy(warning),
            });
        }
        if let Some(warning) = retired_code_warning(db, item.procedure_code_id)? {
            warnings.push(PlanItemWarning {
                item_index,
                warning,
            });
        }
    }
    Ok(warnings)
}

fn retired_code_warning(db: &Db, procedure_code_id: &str) -> rusqlite::Result<Option<PlanWarning>> {
    procedure_codes::retired_today(db, procedure_code_id)?
        .map(|retired_in| {
            Ok(PlanWarning::RetiredCode {
                retired_in,
                replacement_code_ids: procedure_codes::replacement_code_ids(db, procedure_code_id)?,
            })
        })
        .transpose()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExpectedFigures {
    pub fee_cents: Option<i64>,
    pub patient_cents: Option<i64>,
}

pub fn accept_plan_item(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    expected: &ExpectedFigures,
) -> Result<String, CommandError> {
    accept_plan_item_deciding(db, request, plan_item_id, expected, &[plan_item_id])
}

pub fn accept_plan_item_deciding(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    expected: &ExpectedFigures,
    deciding: &[&str],
) -> Result<String, CommandError> {
    decide_plan_item(
        db,
        request,
        plan_item_id,
        ACCEPT_PLAN_ITEM,
        Decision::Accept,
        expected,
        deciding,
    )
}

pub fn decline_plan_item(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    reason: Option<&str>,
    follow_up_on: Option<NaiveDate>,
    expected: &ExpectedFigures,
) -> Result<String, CommandError> {
    decline_plan_item_deciding(
        db,
        request,
        plan_item_id,
        (reason, follow_up_on),
        expected,
        &[plan_item_id],
    )
}

pub fn decline_plan_item_deciding(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    (reason, follow_up_on): (Option<&str>, Option<NaiveDate>),
    expected: &ExpectedFigures,
    deciding: &[&str],
) -> Result<String, CommandError> {
    decide_plan_item(
        db,
        request,
        plan_item_id,
        DECLINE_PLAN_ITEM,
        Decision::Decline {
            reason: reason.map(str::trim).filter(|reason| !reason.is_empty()),
            follow_up_on,
        },
        expected,
        deciding,
    )
}

fn decide_plan_item(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    operation: &str,
    decision: Decision,
    expected: &ExpectedFigures,
    deciding: &[&str],
) -> Result<String, CommandError> {
    let patient_id = match plan_item_chart(db, plan_item_id)? {
        Some(chart_id) => patient_of_chart(db, &chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        operation,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| {
            write_decision(
                db,
                request,
                plan_item_id,
                operation,
                decision,
                (expected, deciding),
                command_id,
            )
        },
    )
}

pub fn set_plan_item_referred(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    referred: bool,
) -> Result<String, CommandError> {
    let patient_id = match plan_item_chart(db, plan_item_id)? {
        Some(chart_id) => patient_of_chart(db, &chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        SET_PLAN_ITEM_REFERRED,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| write_referral(db, request, plan_item_id, referred, command_id),
    )
}

pub fn set_plan_phase_target(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    phase: i64,
    target_on: Option<NaiveDate>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        SET_PLAN_PHASE_TARGET,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| write_phase_target(db, request, chart_id, (phase, target_on), command_id),
    )
}

pub fn link_plan_alternatives(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    (item_ids, longevity_notes): (&[&str], &[Option<&str>]),
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        LINK_PLAN_ALTERNATIVES,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| {
            write_alternatives(
                db,
                request,
                chart_id,
                (item_ids, longevity_notes),
                command_id,
            )
        },
    )
}

pub fn attach_to_appointment(
    db: &Db,
    request: &CommandRequest,
    attachment: &Attachment,
) -> Result<String, CommandError> {
    let patient_id = match appointment_chart(db, attachment.appointment_id)? {
        Some(chart_id) => patient_of_chart(db, &chart_id)?,
        None => None,
    };
    let office_id = appointment_office(db, attachment.appointment_id)?;
    commands::run_refusable(
        db,
        ATTACH_TO_APPOINTMENT,
        request,
        Access {
            permission: Permission::ScheduleBook,
            office_id: office_id.as_deref(),
        },
        patient_id.as_deref(),
        |db, command_id| write_attachment(db, request, attachment, command_id),
    )
}

fn plan_target(plan_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: PLAN_TABLE,
        id: plan_id,
    }
}

pub fn stored_plan(
    db: &Db,
    reader: &Reader,
    plan_id: &str,
) -> Result<Option<PlanProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_PLAN,
        VIEW_CHART,
        plan_target(plan_id),
        |db| load_plan(db, plan_id),
    )
}

pub(crate) fn load_plan(db: &Db, plan_id: &str) -> rusqlite::Result<Option<PlanProjection>> {
    chart_events::plan::load(db, plan_id)
}

pub fn replay_plan(
    db: &Db,
    reader: &Reader,
    plan_id: &str,
) -> Result<Option<PlanProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_PLAN,
        VIEW_CHART,
        plan_target(plan_id),
        |db| chart_events::plan::replay(db, plan_id),
    )
}

pub fn plan_item_chart(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<String>> {
    chart_events::plan::item_chart_id(db, plan_item_id)
}

pub(crate) fn plan_item_material(
    db: &Db,
    plan_item_id: &str,
) -> rusqlite::Result<Option<(Option<Material>, Option<AlloyGrade>)>> {
    let Some((material, alloy)) = chart_events::plan::item_material(db, plan_item_id)? else {
        return Ok(None);
    };
    Ok(Some((
        parsed_text(0, material, Material::parse)?,
        parsed_text(1, alloy, AlloyGrade::parse)?,
    )))
}

fn plan_chart(db: &Db, plan_id: &str) -> rusqlite::Result<Option<String>> {
    chart_events::plan::chart_id(db, plan_id)
}

fn appointment_chart(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()
}

fn appointment_office(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office_id FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()
}

struct OwnedTarget {
    numbering_system: Option<String>,
    tooth: Option<String>,
    surfaces: Option<String>,
    region_kind: Option<String>,
    region: Option<String>,
}

struct OwnedPlannedItem {
    item_id: Option<String>,
    procedure_code_id: String,
    phase: i64,
    target: Option<OwnedTarget>,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
}

impl OwnedPlannedItem {
    fn from_planned(item: &PlannedItem) -> Self {
        Self {
            item_id: None,
            procedure_code_id: item.procedure_code_id.to_string(),
            phase: item.phase,
            target: item.target.map(|target| OwnedTarget {
                numbering_system: target.numbering_system.map(str::to_string),
                tooth: target.tooth.map(str::to_string),
                surfaces: target.surfaces.map(str::to_string),
                region_kind: target.region_kind.map(str::to_string),
                region: target.region.map(str::to_string),
            }),
            material: item.material,
            alloy: item.alloy,
        }
    }

    fn as_planned(&self) -> PlannedItem<'_> {
        PlannedItem {
            procedure_code_id: &self.procedure_code_id,
            phase: self.phase,
            target: self.target.as_ref().map(|target| AnatomicalTargetInput {
                numbering_system: target.numbering_system.as_deref(),
                tooth: target.tooth.as_deref(),
                surfaces: target.surfaces.as_deref(),
                region_kind: target.region_kind.as_deref(),
                region: target.region.as_deref(),
            }),
            material: self.material,
            alloy: self.alloy,
        }
    }
}

fn carried_items(db: &Db, version_id: &str) -> Result<Vec<OwnedPlannedItem>, ClinicalError> {
    let mut carried = Vec::new();
    for row in chart_events::plan::version_items(db, version_id)? {
        let target = chart_events::plan::item_targets(db, &row.id)?
            .into_iter()
            .next()
            .map(|target| OwnedTarget {
                numbering_system: target.numbering_system,
                tooth: target.tooth,
                surfaces: target.surfaces,
                region_kind: target.region_kind,
                region: target.region,
            });
        carried.push(OwnedPlannedItem {
            item_id: Some(row.id),
            procedure_code_id: row.procedure_code_id,
            phase: row.phase,
            target,
            material: parsed_text(4, row.material, Material::parse)?,
            alloy: parsed_text(5, row.alloy, AlloyGrade::parse)?,
        });
    }
    Ok(carried)
}

pub(crate) fn append_chart_plan_item_without_audit(
    db: &Db,
    chart_id: &str,
    label: &str,
    item: &PlannedItem,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let (plan, owned) = chart_plan_with_appended(db, chart_id, &[*item])?;
    let (_, _, new_item_ids) = write_owned_version_events(db, plan, label, &owned, command_id)?;
    new_item_ids
        .into_iter()
        .next()
        .ok_or(ClinicalError::UnknownPlanItem)
}

fn chart_plan_with_appended(
    db: &Db,
    chart_id: &str,
    items: &[PlannedItem],
) -> Result<(PlanTargetOwned, Vec<OwnedPlannedItem>), ClinicalError> {
    let open = chart_events::plan::latest_current_version_id(
        db,
        chart_id,
        PlanVersionState::Current.as_str(),
    )?;
    let mut owned = Vec::new();
    let plan = if let Some(version_id) = open {
        let plan_id = chart_events::plan::version_plan_id(db, &version_id)?
            .ok_or(ClinicalError::UnknownPlan)?;
        owned.extend(carried_items(db, &version_id)?);
        PlanTargetOwned::ExistingPlan { plan_id }
    } else {
        PlanTargetOwned::NewPlan {
            chart_id: chart_id.to_string(),
        }
    };
    owned.extend(items.iter().map(OwnedPlannedItem::from_planned));
    Ok((plan, owned))
}

enum PlanTargetOwned {
    NewPlan { chart_id: String },
    ExistingPlan { plan_id: String },
}

impl PlanTargetOwned {
    fn as_ref(&self) -> PlanTarget<'_> {
        match self {
            PlanTargetOwned::NewPlan { chart_id } => PlanTarget::NewPlan { chart_id },
            PlanTargetOwned::ExistingPlan { plan_id } => PlanTarget::ExistingPlan { plan_id },
        }
    }
}

fn write_chart_plan_items(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    label: &str,
    items: &[PlannedItem],
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let (plan, owned) = chart_plan_with_appended(db, chart_id, items)?;
    write_owned_version(db, request, plan.as_ref(), label, &owned, command_id)
}

struct CreatedPlanVersion {
    event_id: String,
    chart_id: String,
    plan_id: String,
    version_id: String,
}

enum PlanUndoBlock {
    Clinical,
    Reader,
}

fn plan_domain_refusal(
    error: ClinicalError,
) -> Result<Result<CreatedPlanVersion, PlanUndoBlock>, ClinicalError> {
    match error {
        ClinicalError::Database(_) | ClinicalError::Zone(_) => Err(error),
        _ => Ok(Err(PlanUndoBlock::Clinical)),
    }
}

fn created_plan_version(db: &Db, command_id: &str) -> Result<CreatedPlanVersion, ClinicalError> {
    let rows = chart_events::plan::versions_created_by(db, command_id, VERSION_CREATED_EVENT)?;
    let mut rows = rows.into_iter();
    let Some(created) = rows.next() else {
        return Err(ClinicalError::CommandCreatedNoClinicalStream);
    };
    if rows.next().is_some() {
        return Err(ClinicalError::CommandCreatedNoClinicalStream);
    }
    Ok(CreatedPlanVersion {
        event_id: created.event_id,
        chart_id: created.chart_id,
        plan_id: created.plan_id,
        version_id: created.version_id,
    })
}

fn screen_plan_undo(
    db: &Db,
    command_id: &str,
    created: &CreatedPlanVersion,
) -> Result<(), ClinicalError> {
    let status = match chart_events::plan::version_status(db, &created.version_id) {
        Ok(status) => status,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(ClinicalError::StreamChangedAfterCommand);
        }
        Err(error) => return Err(error.into()),
    };
    let state = parsed_version_state(status)?;
    let later_event_counts =
        chart_events::plan::later_event_counts(db, &created.plan_id, command_id, None)?;
    if transition_version(
        state,
        PlanVersionEvent::Undo,
        PlanVersionContext { later_event_counts },
    )
    .is_err()
    {
        return Err(ClinicalError::StreamChangedAfterCommand);
    }
    if chart_events::plan::command_created_items_have_lab_case(db, command_id)? {
        return Err(ClinicalError::PlanItemHasLabCase);
    }
    if chart_events::plan::command_created_items_are_linked(db, command_id)? {
        return Err(ClinicalError::StreamChangedAfterCommand);
    }
    writable_chart(db, &created.chart_id)?;
    Ok(())
}

fn plan_undo_screen(
    db: &Db,
    reader_id: &str,
    command_id: &str,
) -> Result<Result<CreatedPlanVersion, PlanUndoBlock>, ClinicalError> {
    let created = match created_plan_version(db, command_id) {
        Ok(created) => created,
        Err(error) => return plan_domain_refusal(error),
    };
    if let Err(error) = screen_plan_undo(db, command_id, &created) {
        return plan_domain_refusal(error);
    }
    if !crate::permissions::permits(db, reader_id, &CORRECT_CHART)? {
        return Ok(Err(PlanUndoBlock::Reader));
    }
    if !crate::permissions::authored_on_this_building_day(
        db,
        reader_id,
        Original::ChartCommand(command_id),
    )? {
        return Ok(Err(PlanUndoBlock::Reader));
    }
    Ok(Ok(created))
}

fn write_plan_undo(
    db: &Db,
    request: &CommandRequest,
    undone_command_id: &str,
    reason: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    clinical_corrections::require_reason(reason)?;
    let created = created_plan_version(db, undone_command_id)?;
    screen_plan_undo(db, undone_command_id, &created)?;
    let owner = writable_chart(db, &created.chart_id)?;
    #[derive(serde::Serialize)]
    struct VersionUndonePayload<'a> {
        reason: &'a str,
        undone_command_id: &'a str,
        undone_event_id: &'a str,
        version_id: &'a str,
    }
    let payload = crate::db::to_json(&VersionUndonePayload {
        reason,
        undone_command_id,
        undone_event_id: &created.event_id,
        version_id: &created.version_id,
    })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &created.chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &created.plan_id,
            event_type: VERSION_UNDONE_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        UNDO,
        PLAN_VERSION_TABLE,
        &created.version_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(undone_command_id.to_string())
}

fn write_version(
    db: &Db,
    request: &CommandRequest,
    version: &PlanVersion,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owned: Vec<OwnedPlannedItem> = version
        .items
        .iter()
        .map(OwnedPlannedItem::from_planned)
        .collect();
    write_owned_version(db, request, version.plan, version.label, &owned, command_id)
}

fn write_owned_version_events(
    db: &Db,
    plan: PlanTargetOwned,
    label: &str,
    items: &[OwnedPlannedItem],
    command_id: &Command,
) -> Result<(String, String, Vec<String>), ClinicalError> {
    let (plan_id, chart_id) = match plan {
        PlanTargetOwned::NewPlan { chart_id } => (new_ulid(db)?, chart_id),
        PlanTargetOwned::ExistingPlan { plan_id } => (
            plan_id.clone(),
            plan_chart(db, &plan_id)?.ok_or(ClinicalError::UnknownPlan)?,
        ),
    };
    let owner = writable_chart(db, &chart_id)?;
    for item in items {
        require_reference(db, Reference::ProcedureCode, &item.procedure_code_id)?;
        require_alloy_on_metal(item.material, item.alloy)?;
    }
    let version_id = new_ulid(db)?;
    let version_number = next_version_number(db, &plan_id)?;
    if let Some(state) = current_version_state(db, &plan_id)? {
        transition_version(state, PlanVersionEvent::Supersede, QUIET_VERSION)
            .map_err(clinical_refusal)?;
    }
    let append = |event_type: &str, payload: &str| {
        chart_events::append_event(
            db,
            command_id,
            db.now_utc(),
            &NewEvent {
                chart_id: &chart_id,
                stream_type: StreamType::TreatmentPlan,
                stream_id: &plan_id,
                event_type,
                schema_version: SCHEMA_VERSION,
                payload,
            },
        )
    };
    append(
        VERSION_CREATED_EVENT,
        &version_payload(db, &version_id, version_number, label)?,
    )?;
    let mut new_item_ids = Vec::new();
    for item in items {
        let item_id = match &item.item_id {
            Some(item_id) => item_id.clone(),
            None => {
                let id = new_ulid(db)?;
                new_item_ids.push(id.clone());
                id
            }
        };
        let planned = item.as_planned();
        if let Some(target) = &planned.target {
            require_valid_region(target)?;
        }
        append(
            ITEM_ADDED_EVENT,
            &item_payload(db, &version_id, &item_id, &planned)?,
        )?;
    }
    Ok((version_id, owner.patient_id, new_item_ids))
}

fn write_owned_version(
    db: &Db,
    request: &CommandRequest,
    plan: PlanTarget,
    label: &str,
    items: &[OwnedPlannedItem],
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owned_target = match plan {
        PlanTarget::NewPlan { chart_id } => PlanTargetOwned::NewPlan {
            chart_id: chart_id.to_string(),
        },
        PlanTarget::ExistingPlan { plan_id } => PlanTargetOwned::ExistingPlan {
            plan_id: plan_id.to_string(),
        },
    };
    let (version_id, patient_id, _) =
        write_owned_version_events(db, owned_target, label, items, command_id)?;
    commands::audit_success(
        db,
        request,
        SAVE_PLAN_VERSION,
        PLAN_VERSION_TABLE,
        &version_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(version_id)
}

fn next_version_number(db: &Db, plan_id: &str) -> rusqlite::Result<i64> {
    let latest = chart_events::plan::max_version_number(db, plan_id)?;
    Ok(latest.map_or(FIRST_VERSION_NUMBER, |latest| latest + 1))
}

fn version_payload(
    _db: &Db,
    version_id: &str,
    version_number: i64,
    label: &str,
) -> rusqlite::Result<String> {
    #[derive(serde::Serialize)]
    struct VersionPayload<'a> {
        version_id: &'a str,
        version_number: i64,
        label: &'a str,
    }
    crate::db::to_json(&VersionPayload {
        version_id,
        version_number,
        label,
    })
}

fn item_payload(
    _db: &Db,
    version_id: &str,
    item_id: &str,
    item: &PlannedItem,
) -> rusqlite::Result<String> {
    let target = item.target.map(|target| AnatomicalTargetInput {
        numbering_system: target.numbering_system.or_else(|| {
            matches!(target.region_kind, Some("arch" | "quadrant" | "sextant"))
                .then_some("universal")
        }),
        ..target
    });
    #[derive(serde::Serialize)]
    struct ItemPayload<'a> {
        version_id: &'a str,
        item_id: &'a str,
        procedure_code_id: &'a str,
        phase: i64,
        material: Option<&'a str>,
        alloy: Option<&'a str>,
        target: Option<AnatomicalTargetInput<'a>>,
    }
    crate::db::to_json(&ItemPayload {
        version_id,
        item_id,
        procedure_code_id: item.procedure_code_id,
        phase: item.phase,
        material: item.material.map(Material::as_str),
        alloy: item.alloy.map(AlloyGrade::as_str),
        target,
    })
}

#[derive(Clone, Copy)]
enum Decision<'a> {
    Accept,
    Decline {
        reason: Option<&'a str>,
        follow_up_on: Option<NaiveDate>,
    },
}

fn write_decision(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    operation: &str,
    decision: Decision,
    (expected, deciding): (&ExpectedFigures, &[&str]),
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let item = stored_plan_item(db, plan_item_id, chart_events::next_position(db)?)?;
    let owner = writable_chart(db, &item.chart_id)?;
    let (event, event_type) = match decision {
        Decision::Accept => (PlanItemEvent::Accept, ITEM_ACCEPTED_EVENT),
        Decision::Decline { .. } => (PlanItemEvent::Decline, ITEM_DECLINED_EVENT),
    };
    transition(item.state, event, &item.ctx).map_err(clinical_refusal)?;
    require_figures_unchanged(db, &item.chart_id, plan_item_id, expected, deciding)?;
    let estimate_id =
        store_decision_estimate(db, &item.chart_id, plan_item_id, deciding, command_id)?;
    let (reason, follow_up_on) = match decision {
        Decision::Accept => (None, None),
        Decision::Decline {
            reason,
            follow_up_on,
        } => (reason, follow_up_on),
    };
    let payload = match decision {
        Decision::Accept => {
            #[derive(serde::Serialize)]
            struct AcceptPayload<'a> {
                item_id: &'a str,
                estimate_id: Option<&'a str>,
            }
            crate::db::to_json(&AcceptPayload {
                item_id: plan_item_id,
                estimate_id: estimate_id.as_deref(),
            })?
        }
        Decision::Decline { .. } => {
            #[derive(serde::Serialize)]
            struct DeclinePayload<'a> {
                item_id: &'a str,
                reason: Option<&'a str>,
                follow_up_on: Option<String>,
                estimate_id: Option<&'a str>,
            }
            crate::db::to_json(&DeclinePayload {
                item_id: plan_item_id,
                reason,
                follow_up_on: follow_up_on.map(date_text),
                estimate_id: estimate_id.as_deref(),
            })?
        }
    };
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &item.chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &item.plan_id,
            event_type,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    if matches!(decision, Decision::Accept) {
        require_no_option_done(db, plan_item_id)?;
        decline_other_options(db, &item, (plan_item_id, CHOSE_ANOTHER_OPTION), command_id)?;
    }
    commands::audit_success(
        db,
        request,
        operation,
        PLAN_ITEM_TABLE,
        plan_item_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if matches!(decision, Decision::Accept) {
        let office_id: Option<String> = db
            .conn()
            .query_row(
                "SELECT home_office_id FROM patient WHERE id = ?1",
                [&owner.patient_id],
                |row| row.get(0),
            )
            .optional()?;
        domain_events::append_domain_event(
            db,
            command_id,
            &NewDomainEvent {
                event_type: DomainEventType::PlanAccepted,
                entity_kind: PLAN_TABLE,
                entity_id: &item.plan_id,
                office_id: office_id.as_deref(),
                patient_id: Some(&owner.patient_id),
                payload_json: serde_json::json!({
                    "chart_id": item.chart_id,
                    "plan_item_id": plan_item_id,
                })
                .to_string(),
            },
        )?;
    }
    Ok(plan_item_id.to_string())
}

pub fn refuse_undecidable_item(
    db: &Db,
    plan_item_id: &str,
    accepting: bool,
) -> Result<(), CommandError> {
    let item = stored_plan_item(db, plan_item_id, chart_events::next_position(db)?)?;
    let event = if accepting {
        PlanItemEvent::Accept
    } else {
        PlanItemEvent::Decline
    };
    transition(item.state, event, &item.ctx).map_err(clinical_refusal)?;
    Ok(())
}

fn require_no_option_done(db: &Db, plan_item_id: &str) -> Result<(), ClinicalError> {
    if chart_events::plan::completed_alongside(db, plan_item_id)? {
        return Err(ClinicalError::PlanOptionAlreadyDone);
    }
    Ok(())
}

pub(crate) fn decline_options_after_completion(
    db: &Db,
    plan_item_id: &str,
    command_id: &Command,
) -> Result<(), ClinicalError> {
    let row =
        chart_events::plan::item_row(db, plan_item_id)?.ok_or(ClinicalError::UnknownPlanItem)?;
    let item = StoredPlanItem {
        plan_id: row.plan_id,
        chart_id: row.chart_id,
        state: parsed_item_state(row.item_status)?,
        ctx: PlanItemContext {
            version_current: true,
            live_procedure_linked: true,
        },
    };
    decline_other_options(db, &item, (plan_item_id, ANOTHER_OPTION_DONE), command_id)
}

fn decline_other_options(
    db: &Db,
    item: &StoredPlanItem,
    (plan_item_id, reason): (&str, &str),
    command_id: &Command,
) -> Result<(), ClinicalError> {
    for (sibling_id, status, _) in chart_events::plan::offered_alongside(db, plan_item_id)? {
        let completed = chart_events::plan::completion_procedure_id(db, &sibling_id)?.is_some();
        if completed || status == PlanItemState::Declined.as_str() {
            continue;
        }
        #[derive(serde::Serialize)]
        struct SiblingDeclinePayload<'a> {
            item_id: &'a str,
            reason: &'a str,
            follow_up_on: Option<&'a str>,
            estimate_id: Option<&'a str>,
        }
        let payload = crate::db::to_json(&SiblingDeclinePayload {
            item_id: &sibling_id,
            reason,
            follow_up_on: None,
            estimate_id: None,
        })?;
        chart_events::append_event(
            db,
            command_id,
            db.now_utc(),
            &NewEvent {
                chart_id: &item.chart_id,
                stream_type: StreamType::TreatmentPlan,
                stream_id: &item.plan_id,
                event_type: ITEM_DECLINED_EVENT,
                schema_version: SCHEMA_VERSION,
                payload: &payload,
            },
        )?;
    }
    Ok(())
}

fn require_figures_unchanged(
    db: &Db,
    chart_id: &str,
    plan_item_id: &str,
    expected: &ExpectedFigures,
    deciding: &[&str],
) -> Result<(), ClinicalError> {
    if *expected == ExpectedFigures::default() {
        return Ok(());
    }
    let inputs = chart_events::plan::estimate_inputs(db, chart_id, plan_item_id)?;
    let today = local_time::local_today(db, &inputs.office_id)?;
    let provider = coverage::estimate_provider_id(db, chart_id, today)?;
    let effective_provider = provider.as_deref().unwrap_or(NO_PROVIDER);
    let recorded_at = chart_events::plan::item_recorded_at(db, plan_item_id)?;
    let item_date = local_time::local_date_at(db, &inputs.office_id, recorded_at.0)?;
    if let Some(fee_cents) = expected.fee_cents {
        let current = fee_catalog::plan_item_fee_cents_for(
            db,
            chart_id,
            effective_provider,
            &inputs.procedure_code_id,
            &inputs.office_id,
            today,
            item_date,
        )?;
        if current != Some(fee_cents) {
            return Err(ClinicalError::PlanEstimateChanged);
        }
    }
    if let Some(patient_cents) = expected.patient_cents {
        let version_estimates = coverage::plan_version_estimates_for(
            db,
            chart_id,
            &inputs.version_id,
            &inputs.office_id,
            effective_provider,
            today,
            deciding,
        )?;
        let current = version_estimates
            .get(plan_item_id)
            .and_then(|result| result.as_ref().ok())
            .and_then(|computed| computed.amounts())
            .map(|amounts| amounts.patient_cents);
        if current != Some(patient_cents) {
            return Err(ClinicalError::PlanEstimateChanged);
        }
    }
    Ok(())
}

fn store_decision_estimate(
    db: &Db,
    chart_id: &str,
    plan_item_id: &str,
    deciding: &[&str],
    command_id: &str,
) -> Result<Option<String>, ClinicalError> {
    let inputs = chart_events::plan::estimate_inputs(db, chart_id, plan_item_id)?;
    let today = local_time::local_today(db, &inputs.office_id)?;
    let provider = coverage::estimate_provider_id(db, chart_id, today)?;
    let effective_provider = provider.as_deref().unwrap_or(NO_PROVIDER);
    let estimate = NewEstimate {
        chart_id,
        procedure_code_id: &inputs.procedure_code_id,
        office_id: &inputs.office_id,
        provider_id: effective_provider,
        service_date: today,
    };
    let version_estimates = coverage::plan_version_estimates_for(
        db,
        chart_id,
        &inputs.version_id,
        &inputs.office_id,
        effective_provider,
        today,
        deciding,
    )?;
    match version_estimates.get(plan_item_id) {
        Some(Ok(computed)) if computed.has_coverage() => {
            Ok(Some(coverage::insert(db, &estimate, computed, command_id)?))
        }
        _ => Ok(None),
    }
}

pub(crate) fn mark_referred_for_outgoing_referral(
    db: &Db,
    plan_item_id: &str,
    command_id: &Command,
) -> Result<(), ClinicalError> {
    let item = stored_plan_item(db, plan_item_id, chart_events::next_position(db)?)?;
    writable_chart(db, &item.chart_id)?;
    referral_guard(&item.ctx).map_err(clinical_refusal)?;
    if chart_events::plan::item_referred(db, plan_item_id)? == Some(true) {
        return Ok(());
    }
    #[derive(serde::Serialize)]
    struct ReferredPayload<'a> {
        item_id: &'a str,
        referred: bool,
    }
    let payload = crate::db::to_json(&ReferredPayload {
        item_id: plan_item_id,
        referred: true,
    })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &item.chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &item.plan_id,
            event_type: ITEM_REFERRED_SET_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(())
}

fn write_referral(
    db: &Db,
    request: &CommandRequest,
    plan_item_id: &str,
    referred: bool,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let item = stored_plan_item(db, plan_item_id, chart_events::next_position(db)?)?;
    let owner = writable_chart(db, &item.chart_id)?;
    referral_guard(&item.ctx).map_err(clinical_refusal)?;
    #[derive(serde::Serialize)]
    struct ReferredPayload<'a> {
        item_id: &'a str,
        referred: bool,
    }
    let payload = crate::db::to_json(&ReferredPayload {
        item_id: plan_item_id,
        referred,
    })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &item.chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &item.plan_id,
            event_type: ITEM_REFERRED_SET_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        SET_PLAN_ITEM_REFERRED,
        PLAN_ITEM_TABLE,
        plan_item_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(plan_item_id.to_string())
}

fn write_phase_target(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    (phase, target_on): (i64, Option<NaiveDate>),
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    let plan_id = chart_events::plan::current_plan_with_phase(db, chart_id, phase)?
        .ok_or(ClinicalError::PlanPhaseUnknown { phase })?;
    #[derive(serde::Serialize)]
    struct PhaseTargetPayload {
        phase: i64,
        target_on: Option<String>,
    }
    let payload = crate::db::to_json(&PhaseTargetPayload {
        phase,
        target_on: target_on.map(date_text),
    })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &plan_id,
            event_type: PHASE_TARGETED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        SET_PLAN_PHASE_TARGET,
        PLAN_TABLE,
        &plan_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(plan_id)
}

fn write_alternatives(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    (item_ids, longevity_notes): (&[&str], &[Option<&str>]),
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, chart_id)?;
    if item_ids.len() != longevity_notes.len() {
        return Err(ClinicalError::PlanAlternativeNotesMismatch);
    }
    let distinct: BTreeSet<&str> = item_ids.iter().copied().collect();
    if distinct.len() < 2 || distinct.len() != item_ids.len() {
        return Err(ClinicalError::PlanAlternativesNeedTwo);
    }
    let plan_id = require_offerable(db, chart_id, item_ids)?;
    let notes: Vec<Option<&str>> = longevity_notes
        .iter()
        .map(|note| note.map(str::trim).filter(|note| !note.is_empty()))
        .collect();
    #[derive(serde::Serialize)]
    struct AlternativesPayload<'a> {
        item_ids: &'a [&'a str],
        longevity_notes: &'a [Option<&'a str>],
    }
    let payload = crate::db::to_json(&AlternativesPayload {
        item_ids,
        longevity_notes: &notes,
    })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id,
            stream_type: StreamType::TreatmentPlan,
            stream_id: &plan_id,
            event_type: ALTERNATIVES_LINKED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        LINK_PLAN_ALTERNATIVES,
        PLAN_TABLE,
        &plan_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(plan_id)
}

fn require_offerable(db: &Db, chart_id: &str, item_ids: &[&str]) -> Result<String, ClinicalError> {
    let version_id = chart_events::plan::latest_current_version_id(
        db,
        chart_id,
        PlanVersionState::Current.as_str(),
    )?
    .ok_or(ClinicalError::PlanAlternativeUnavailable)?;
    let plan_id =
        chart_events::plan::version_plan_id(db, &version_id)?.ok_or(ClinicalError::UnknownPlan)?;
    let listed = chart_events::plan::version_items(db, &version_id)?;
    for item_id in item_ids {
        let Some(item) = listed.iter().find(|item| item.id == *item_id) else {
            return Err(match plan_item_chart(db, item_id)? {
                None => ClinicalError::UnknownPlanItem,
                Some(_) => ClinicalError::PlanAlternativeUnavailable,
            });
        };
        let grouped = item.alternative_to.is_some()
            || listed
                .iter()
                .any(|other| other.alternative_to.as_deref() == Some(item_id));
        if grouped || !is_open_plan_item(item.completed, PROPOSED_STATUS, item.referred) {
            return Err(ClinicalError::PlanAlternativeUnavailable);
        }
        if item.status != PROPOSED_STATUS {
            return Err(ClinicalError::PlanAlternativeNotProposed {
                item: item_name(db, chart_id, item_id)?,
            });
        }
    }
    Ok(plan_id)
}

fn item_name(db: &Db, chart_id: &str, plan_item_id: &str) -> Result<String, ClinicalError> {
    let inputs = chart_events::plan::estimate_inputs(db, chart_id, plan_item_id)?;
    let today = local_time::local_today(db, &inputs.office_id)?;
    Ok(crate::chart_summary::item_text(db, plan_item_id, today)?)
}

pub(crate) fn write_attachment(
    db: &Db,
    request: &CommandRequest,
    attachment: &Attachment,
    command_id: &str,
) -> Result<String, ClinicalError> {
    let appointment_chart_id = appointment_chart(db, attachment.appointment_id)?
        .ok_or(ClinicalError::UnknownAppointment)?;
    let item_chart_id = match attachment.item {
        AppointmentItem::PlanItem(id) => {
            plan_item_chart(db, id)?.ok_or(ClinicalError::UnknownPlanItem)?
        }
        AppointmentItem::Procedure(id) => {
            procedure_chart(db, id)?.ok_or(ClinicalError::UnknownProcedure)?
        }
    };
    if item_chart_id != appointment_chart_id {
        return Err(ClinicalError::ItemOnAnotherChart);
    }
    let patient_id = patient_of_chart(db, &appointment_chart_id)?;
    insert_appointment_item(
        db,
        request,
        ATTACH_TO_APPOINTMENT,
        attachment,
        patient_id.as_deref(),
        command_id,
    )
}

fn insert_appointment_item(
    db: &Db,
    request: &CommandRequest,
    action: &str,
    attachment: &Attachment,
    patient_id: Option<&str>,
    command_id: &str,
) -> Result<String, ClinicalError> {
    let (plan_item_id, procedure_id) = match attachment.item {
        AppointmentItem::PlanItem(id) => (Some(id), None),
        AppointmentItem::Procedure(id) => (None, Some(id)),
    };
    let item_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO appointment_item (id, position, appointment_id, plan_item_id, procedure_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_item), ?2, ?3, ?4)",
        params![
            item_id,
            attachment.appointment_id,
            plan_item_id,
            procedure_id
        ],
    )?;
    commands::audit_success(
        db,
        request,
        action,
        APPOINTMENT_ITEM_TABLE,
        &item_id,
        patient_id,
        command_id,
    )?;
    Ok(item_id)
}

pub(crate) fn require_visit_on_chart(
    db: &Db,
    appointment_id: &str,
    chart_id: &str,
) -> Result<(), ClinicalError> {
    let visit_chart_id =
        appointment_chart(db, appointment_id)?.ok_or(ClinicalError::UnknownAppointment)?;
    if visit_chart_id == chart_id {
        Ok(())
    } else {
        Err(ClinicalError::ItemOnAnotherChart)
    }
}

pub(crate) struct CompletedWork<'a> {
    pub(crate) appointment_id: &'a str,
    pub(crate) procedure_id: &'a str,
    pub(crate) plan_item_id: Option<&'a str>,
    pub(crate) service_date: NaiveDate,
    pub(crate) office_id: &'a str,
}

pub(crate) fn link_completed_procedure(
    db: &Db,
    request: &CommandRequest,
    work: &CompletedWork,
    patient_id: &str,
    command_id: &str,
) -> Result<(), ClinicalError> {
    let (status, starts_local, ends_local, office_id): (String, String, String, String) =
        db.conn().query_row(
            "SELECT status, starts_local, ends_local, office_id FROM appointment WHERE id = ?1",
            [work.appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    let cancelled = status == AppointmentStatus::Cancelled.as_str();
    let on_another_day = !covers_day(
        stored_local(&starts_local)?,
        stored_local(&ends_local)?,
        work.service_date,
    );
    let at_another_office = office_id != work.office_id;
    if cancelled || on_another_day || at_another_office || plan_item_attached(db, work)? {
        return Ok(());
    }
    insert_appointment_item(
        db,
        request,
        LINK_PROCEDURE_TO_VISIT,
        &Attachment {
            appointment_id: work.appointment_id,
            item: AppointmentItem::Procedure(work.procedure_id),
        },
        Some(patient_id),
        command_id,
    )?;
    Ok(())
}

pub(crate) fn stored_local(text: &str) -> rusqlite::Result<NaiveDateTime> {
    parse_local_datetime(text)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(0, "local".into(), Type::Text))
}

fn plan_item_attached(db: &Db, work: &CompletedWork) -> rusqlite::Result<bool> {
    let Some(plan_item_id) = work.plan_item_id else {
        return Ok(false);
    };
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM appointment_item \
                        WHERE appointment_id = ?1 AND plan_item_id = ?2)",
        params![work.appointment_id, plan_item_id],
        |row| row.get(0),
    )
}

struct StoredPlanItem {
    plan_id: String,
    chart_id: String,
    state: PlanItemState,
    ctx: PlanItemContext,
}

pub(crate) fn require_plan_item_completion(
    db: &Db,
    plan_item_id: &str,
) -> Result<(), ClinicalError> {
    let item = stored_plan_item(db, plan_item_id, chart_events::next_position(db)?)?;
    transition(item.state, PlanItemEvent::Complete, &item.ctx).map_err(clinical_refusal)?;
    Ok(())
}

pub(crate) struct PlanItemCompletion {
    pub state: PlanItemState,
    pub ctx: PlanItemContext,
}

pub(crate) fn plan_item_completion(
    db: &Db,
    plan_item_id: &str,
    as_of_event_id: &str,
) -> Result<PlanItemCompletion, ClinicalError> {
    let item = stored_plan_item(
        db,
        plan_item_id,
        chart_events::position_of(db, as_of_event_id)?,
    )?;
    Ok(PlanItemCompletion {
        state: item.state,
        ctx: item.ctx,
    })
}

fn stored_plan_item(
    db: &Db,
    plan_item_id: &str,
    as_of_position: i64,
) -> Result<StoredPlanItem, ClinicalError> {
    let Some(row) = chart_events::plan::item_row(db, plan_item_id)? else {
        return Err(ClinicalError::UnknownPlanItem);
    };
    let live = chart_events::procedure::plan_item_linked_by_live_procedure_before(
        db,
        plan_item_id,
        as_of_position,
    )?;
    let specialist_completed =
        crate::referrals::plan_item_specialist_completed(db, plan_item_id)?.is_some();
    Ok(StoredPlanItem {
        plan_id: row.plan_id,
        chart_id: row.chart_id,
        state: parsed_item_state(row.item_status)?,
        ctx: PlanItemContext {
            version_current: parsed_version_state(row.version_status)? == PlanVersionState::Current,
            live_procedure_linked: live || specialist_completed,
        },
    })
}

fn current_version_state(
    db: &Db,
    plan_id: &str,
) -> Result<Option<PlanVersionState>, ClinicalError> {
    let status = chart_events::plan::version_status_matching(
        db,
        plan_id,
        PlanVersionState::Current.as_str(),
    )?;
    status.map(parsed_version_state).transpose()
}

fn parsed_text<T>(
    index: usize,
    text: Option<String>,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    text.map(|text| parse(&text).ok_or(rusqlite::Error::InvalidColumnType(index, text, Type::Text)))
        .transpose()
}

fn parsed_item_state(status: String) -> Result<PlanItemState, ClinicalError> {
    PlanItemState::parse(&status).ok_or_else(|| unknown_status(status))
}

fn parsed_version_state(status: String) -> Result<PlanVersionState, ClinicalError> {
    PlanVersionState::parse(&status).ok_or_else(|| unknown_status(status))
}

fn unknown_status(status: String) -> ClinicalError {
    ClinicalError::Database(rusqlite::Error::InvalidColumnType(0, status, Type::Text))
}
