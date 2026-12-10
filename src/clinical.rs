use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};
use prakari_rules::patient_record_lifecycle::ACTIVE_RECORD_STATE;
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, NewEvent, StreamType};
use crate::chart_state;
use crate::code_anatomy::{self, CodeAnatomyWarning};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::domain_events::{self, DomainEventType, NewDomainEvent};
use crate::fee_catalog::{chosen_fee_cents_on, chosen_fee_schedule};
use crate::finding_types::{
    AlloyGrade, ChartState, FindingScope, FindingType, Material, MissingReason,
};
use crate::ids::new_ulid;
use crate::local_time::ZoneError;
use crate::patients::display_name;
use crate::perio::exam_lifecycle::ExamState;
use crate::permissions::{Access, Permission};
use crate::plans::{self, plan_item_chart, plan_item_material, require_plan_item_completion};
use crate::procedure_codes;

pub use prakari_rules::clinical_lifecycle::{finding_lifecycle, procedure_lifecycle};

pub(crate) use finding_lifecycle::{FindingContext, FindingEvent, FindingState};
pub(crate) use procedure_lifecycle::{
    ENTERED_IN_ERROR_STATUS, ProcedureContext, ProcedureEvent, ProcedureState,
};

pub fn counts(status: &str) -> bool {
    ProcedureState::parse(status)
        .map(ProcedureState::counts)
        .or_else(|| FindingState::parse(status).map(FindingState::counts))
        .unwrap_or(true)
}

pub(crate) fn require_appointment_on_chart(
    db: &Db,
    appointment_id: &str,
    chart_id: &str,
) -> Result<(), ClinicalError> {
    let owner: Option<String> = db
        .conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            params![appointment_id],
            |row| row.get(0),
        )
        .optional()?;
    match owner {
        Some(owner) if owner == chart_id => Ok(()),
        _ => Err(ClinicalError::UnknownAppointment),
    }
}

const COMPLETE_PROCEDURE: &str = "complete_procedure";
const RECORD_FINDING: &str = "record_finding";
const OVERRIDE_MISSING_TOOTH: &str = "override_missing_tooth";
const PROCEDURE_TABLE: &str = "procedure";
const FINDING_TABLE: &str = "finding";
const OFFICE_CHART_ROLE: &str = "office";
pub(crate) const SCHEMA_VERSION: i64 = 1;
const STORED_PROCEDURE: &str = "stored_procedure";
const REPLAY_PROCEDURE: &str = "replay_procedure";
const STORED_FINDING: &str = "stored_finding";
const REPLAY_FINDING: &str = "replay_finding";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct AnatomicalTargetInput<'a> {
    pub numbering_system: Option<&'a str>,
    pub tooth: Option<&'a str>,
    pub surfaces: Option<&'a str>,
    pub region_kind: Option<&'a str>,
    pub region: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletedProcedure<'a> {
    pub chart_id: &'a str,
    pub procedure_code_id: &'a str,
    pub service_date: NaiveDate,
    pub provider_id: &'a str,
    pub office_id: &'a str,
    pub target: AnatomicalTargetInput<'a>,
    pub plan_item_id: Option<&'a str>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub missing_tooth_override: Option<&'a str>,
    pub appointment_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureCompletion {
    pub procedure_id: String,
    pub warnings: Vec<CodeAnatomyWarning>,
    pub clinical_warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingRecording {
    pub finding_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedFinding<'a> {
    pub chart_id: &'a str,
    pub finding_type: &'a str,
    pub observed_on: NaiveDate,
    pub target: Option<AnatomicalTargetInput<'a>>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub label: Option<&'a str>,
    pub missing_reason: Option<MissingReason>,
    pub missing_tooth_override: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    Office,
    Provider,
    ProcedureCode,
    FeeSchedule,
    Lab,
}

impl Reference {
    fn existence_query(self) -> &'static str {
        match self {
            Reference::Office => "SELECT 1 FROM office WHERE id = ?1",
            Reference::Provider => "SELECT 1 FROM provider WHERE id = ?1",
            Reference::ProcedureCode => "SELECT 1 FROM procedurecode WHERE id = ?1",
            Reference::FeeSchedule => "SELECT 1 FROM fee_schedule WHERE id = ?1",
            Reference::Lab => "SELECT 1 FROM lab WHERE id = ?1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryUndoCause {
    ReadingsStand,
    Revised,
    Staged,
    Finished,
}

#[derive(Debug)]
pub enum ClinicalError {
    UnknownChart,
    ImportedChartIsReadOnly,
    UnknownHistoryEntry,
    EntryEnteredInError,
    EntryInactive,
    InvalidBloodPressure,
    DiastolicNotBelowSystolic,
    InvalidPulse,
    InvalidAsaClass,
    InvalidTobaccoDetail,
    InvalidHba1c,
    PremedRegimenRequired,
    UnknownRiskFlag,
    RiskFlagAlreadyActive,
    NoActivePremedFlag,
    ReasonRequired,
    ActiveAllergiesOnChart,
    NothingToReview,
    AcknowledgmentSignerRequired,
    UnknownAcknowledgmentSigner,
    AcknowledgmentDateInFuture,
    UnknownNote,
    NoteBodyRequired,
    NoteRevisionNotFound,
    NoteAlreadySigned,
    NoteNewerRevisionSigned,
    UnknownPlan,
    UnknownPlanItem,
    PlanItemNotAcceptable,
    PlanItemNotDeclinable,
    PlanVersionSuperseded,
    PlanItemAlreadyCompleted,
    PlanEstimateChanged,
    PlanItemDeclined,
    PlanItemNotOnChart,
    PlanItemHasLabCase,
    NoLabCase,
    UnknownLabCase,
    LabCaseAlreadyOut,
    LabCaseAlreadyBack,
    LabCaseAlreadyReached,
    LabCaseNeedsItems,
    LabCaseNeedsDentist,
    LabCaseMaterialRequired,
    ImpressionAfterSend,
    LabCaseDueBeforeSend,
    LabCaseOptionNotChosen { item: String },
    LabCaseRemakeNeedsSameItems,
    LabCaseInvoiceNegative,
    LabCaseVisitNotSeat,
    LabCaseVisitNotLinked,
    LabCaseVisitIsTryIn,
    PlanVersionNotSupersedable,
    UnknownAppointment,
    UnknownProcedure,
    ItemOnAnotherChart,
    AfterPlanViewNeedsSeveralVisits,
    PlanVisitOutOfRange,
    PlanPhaseUnknown { phase: i64 },
    PlanAlternativesNeedTwo,
    PlanAlternativeNotProposed { item: String },
    PlanOptionAlreadyDone,
    PlanAlternativeUnavailable,
    PlanAlternativeNotesMismatch,
    UnknownFindingType,
    UnknownFinding,
    UnknownPerioExam,
    PerioExamFinished,
    PerioExamAlreadyFinished,
    FindingNotRecorded,
    ProcedureHasPostedMoney,
    ProcedureMoneyFieldChanged,
    ProcedureOnDraftClaim,
    ProcedureOnSubmittedClaim,
    CommandCreatedNoClinicalStream,
    StreamChangedAfterCommand,
    CarryNotUndoable(CarryUndoCause),
    ReadingsAlreadyUndone,
    ToothTargetRequired,
    ArchTargetRequired,
    InvalidRegion,
    ExactlyOneToothOrRegion,
    SurfacesWithoutTooth,
    RegionNameRequired,
    RegionNameNotAllowed,
    NumberingSystemRequired,
    SurfacesRequired,
    SurfacesNotAllowed,
    MaterialNotAllowed,
    AlloyNotAllowed,
    MaterialComesFromPlanItem,
    LabelRequired,
    MissingReasonNotAllowed,
    CauseNeedsOneEntry,
    CauseNeedsExtraction,
    CauseNotOfferedForExtraction,
    ToothShownMissing { tooth: String },
    UnknownShowPrimaryCommand,
    UnknownReference(Reference),
    NoCodeEdition,
    CodeNotEffective,
    InvalidEntryDate,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ClinicalError {
    fn from(failure: rusqlite::Error) -> Self {
        ClinicalError::Database(failure)
    }
}

impl From<ZoneError> for ClinicalError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => ClinicalError::Database(failure),
            other => ClinicalError::Zone(other),
        }
    }
}

impl From<ClinicalError> for CommandError {
    fn from(failure: ClinicalError) -> Self {
        match failure {
            ClinicalError::Database(failure) => CommandError::Database(failure),
            ClinicalError::Zone(failure) => CommandError::from(failure),
            other => CommandError::Clinical(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetProjection {
    pub numbering_system: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureProjection {
    pub id: String,
    pub chart_id: String,
    pub procedure_code_id: String,
    pub code_edition: String,
    pub service_date: String,
    pub provider_id: String,
    pub office_id: String,
    pub status: String,
    pub fee_cents: Option<i64>,
    pub material: Option<String>,
    pub alloy: Option<String>,
    pub missing_reason: Option<String>,
    pub last_event_id: String,
    pub targets: Vec<TargetProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingProjection {
    pub id: String,
    pub chart_id: String,
    pub finding_type: String,
    pub observed_on: String,
    pub recorded_at: String,
    pub status: String,
    pub material: Option<String>,
    pub alloy: Option<String>,
    pub label: Option<String>,
    pub missing_reason: Option<String>,
    pub resolved_on: Option<String>,
    pub last_event_id: String,
    pub targets: Vec<TargetProjection>,
}

impl TargetProjection {
    pub(crate) fn place(&self) -> AnatomicalTargetInput<'_> {
        AnatomicalTargetInput {
            numbering_system: self.numbering_system.as_deref(),
            tooth: self.tooth.as_deref(),
            surfaces: self.surfaces.as_deref(),
            region_kind: self.region_kind.as_deref(),
            region: self.region.as_deref(),
        }
    }
}

pub(crate) struct ChartOwner {
    pub(crate) patient_id: String,
}

pub fn complete_procedure(
    db: &Db,
    request: &CommandRequest,
    procedure: &CompletedProcedure,
) -> Result<ProcedureCompletion, CommandError> {
    let patient_id = patient_of_chart(db, procedure.chart_id)?;
    let procedure_id = commands::run_refusable(
        db,
        COMPLETE_PROCEDURE,
        request,
        Access {
            permission: Permission::ChartComplete,
            office_id: Some(procedure.office_id),
        },
        patient_id.as_deref(),
        |db, command_id| complete(db, request, procedure, command_id),
    )?;
    let warnings = code_anatomy::check(db, procedure.procedure_code_id, Some(&procedure.target))?;
    let clinical_warnings = crate::perio::procedure_warnings(
        db,
        procedure.chart_id,
        procedure.procedure_code_id,
        procedure.service_date,
    )?;
    Ok(ProcedureCompletion {
        procedure_id,
        warnings,
        clinical_warnings,
    })
}

pub fn record_finding(
    db: &Db,
    request: &CommandRequest,
    finding: &RecordedFinding,
) -> Result<FindingRecording, CommandError> {
    let patient_id = patient_of_chart(db, finding.chart_id)?;
    let finding_id = commands::run_refusable(
        db,
        RECORD_FINDING,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| record(db, request, finding, command_id),
    )?;
    Ok(FindingRecording { finding_id })
}

pub fn replay_procedure(
    db: &Db,
    reader: &Reader,
    procedure_id: &str,
) -> Result<Option<ProcedureProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_PROCEDURE,
        VIEW_CHART,
        procedure_target(procedure_id),
        |db| chart_events::procedure::replay(db, procedure_id),
    )
}

fn procedure_target(procedure_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: PROCEDURE_TABLE,
        id: procedure_id,
    }
}

fn finding_target(finding_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: FINDING_TABLE,
        id: finding_id,
    }
}

pub fn replay_finding(
    db: &Db,
    reader: &Reader,
    finding_id: &str,
) -> Result<Option<FindingProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_FINDING,
        VIEW_CHART,
        finding_target(finding_id),
        |db| chart_events::finding::replay(db, finding_id),
    )
}

pub fn stored_finding(
    db: &Db,
    reader: &Reader,
    finding_id: &str,
) -> Result<Option<FindingProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_FINDING,
        VIEW_CHART,
        finding_target(finding_id),
        |db| load_finding(db, finding_id),
    )
}

pub(crate) fn load_finding(
    db: &Db,
    finding_id: &str,
) -> rusqlite::Result<Option<FindingProjection>> {
    let row = db
        .conn()
        .query_row(
            "SELECT id, chart_id, finding_type, observed_on, recorded_at, status, material, \
                    alloy, label, missing_reason, resolved_on, last_event_id \
             FROM finding WHERE id = ?1",
            [finding_id],
            |row| {
                Ok(FindingProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    finding_type: row.get(2)?,
                    observed_on: row.get(3)?,
                    recorded_at: row.get(4)?,
                    status: row.get(5)?,
                    material: row.get(6)?,
                    alloy: row.get(7)?,
                    label: row.get(8)?,
                    missing_reason: row.get(9)?,
                    resolved_on: row.get(10)?,
                    last_event_id: row.get(11)?,
                    targets: Vec::new(),
                })
            },
        )
        .optional()?;
    row.map(|projection| {
        Ok(FindingProjection {
            targets: stored_finding_targets(db, finding_id)?,
            ..projection
        })
    })
    .transpose()
}

pub fn stored_procedure(
    db: &Db,
    reader: &Reader,
    procedure_id: &str,
) -> Result<Option<ProcedureProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_PROCEDURE,
        VIEW_CHART,
        procedure_target(procedure_id),
        |db| load_procedure(db, procedure_id),
    )
}

pub(crate) fn load_procedure(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<ProcedureProjection>> {
    let row = db
        .conn()
        .query_row(
            "SELECT id, chart_id, procedure_code_id, code_edition, service_date, provider_id, \
                    office_id, status, fee_cents, material, alloy, missing_reason, \
                    last_event_id \
             FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| {
                Ok(ProcedureProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    procedure_code_id: row.get(2)?,
                    code_edition: row.get(3)?,
                    service_date: row.get(4)?,
                    provider_id: row.get(5)?,
                    office_id: row.get(6)?,
                    status: row.get(7)?,
                    fee_cents: row.get(8)?,
                    material: row.get(9)?,
                    alloy: row.get(10)?,
                    missing_reason: row.get(11)?,
                    last_event_id: row.get(12)?,
                    targets: Vec::new(),
                })
            },
        )
        .optional()?;
    row.map(|projection| {
        Ok(ProcedureProjection {
            targets: stored_targets(db, procedure_id)?,
            ..projection
        })
    })
    .transpose()
}

fn stored_targets(db: &Db, procedure_id: &str) -> rusqlite::Result<Vec<TargetProjection>> {
    owned_targets(db, "procedure_id", procedure_id)
}

fn stored_finding_targets(db: &Db, finding_id: &str) -> rusqlite::Result<Vec<TargetProjection>> {
    owned_targets(db, "finding_id", finding_id)
}

pub(crate) fn require_procedure_event(
    status: &str,
    event: ProcedureEvent,
) -> Result<ProcedureState, ClinicalError> {
    let state = stored_procedure_state(status)?;
    procedure_lifecycle::transition(Some(state), event, &ProcedureContext)
        .map_err(procedure_refusal)
}

pub(crate) fn require_finding_event(
    status: &str,
    event: FindingEvent,
) -> Result<FindingState, ClinicalError> {
    let state = stored_finding_state(status)?;
    finding_lifecycle::transition(Some(state), event, &FindingContext).map_err(finding_refusal)
}

fn stored_procedure_state(status: &str) -> Result<ProcedureState, ClinicalError> {
    ProcedureState::parse(status).ok_or_else(|| unreadable_status(status))
}

fn stored_finding_state(status: &str) -> Result<FindingState, ClinicalError> {
    FindingState::parse(status).ok_or_else(|| unreadable_status(status))
}

fn unreadable_status(status: &str) -> ClinicalError {
    ClinicalError::Database(rusqlite::Error::InvalidColumnType(
        0,
        status.to_string(),
        rusqlite::types::Type::Text,
    ))
}

fn procedure_refusal(refusal: procedure_lifecycle::ProcedureRefusal) -> ClinicalError {
    match refusal {
        procedure_lifecycle::ProcedureRefusal::EnteredInError => ClinicalError::EntryEnteredInError,
        procedure_lifecycle::ProcedureRefusal::NoProcedure
        | procedure_lifecycle::ProcedureRefusal::AlreadyCompleted => {
            ClinicalError::UnknownProcedure
        }
    }
}

fn finding_refusal(refusal: finding_lifecycle::FindingRefusal) -> ClinicalError {
    match refusal {
        finding_lifecycle::FindingRefusal::EnteredInError => ClinicalError::EntryEnteredInError,
        finding_lifecycle::FindingRefusal::NotRecorded => ClinicalError::FindingNotRecorded,
        finding_lifecycle::FindingRefusal::NoFinding
        | finding_lifecycle::FindingRefusal::AlreadyRecorded => ClinicalError::UnknownFinding,
    }
}

pub(crate) fn owned_targets(
    db: &Db,
    owner_column: &str,
    owner_id: &str,
) -> rusqlite::Result<Vec<TargetProjection>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT numbering_system, tooth, surfaces, region_kind, region, last_event_id \
         FROM anatomical_target WHERE {owner_column} = ?1 ORDER BY id"
    ))?;
    statement
        .query_map([owner_id], |row| {
            Ok(TargetProjection {
                numbering_system: row.get(0)?,
                tooth: row.get(1)?,
                surfaces: row.get(2)?,
                region_kind: row.get(3)?,
                region: row.get(4)?,
                last_event_id: row.get(5)?,
            })
        })?
        .collect()
}

pub(crate) fn complete(
    db: &Db,
    request: &CommandRequest,
    procedure: &CompletedProcedure,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, procedure.chart_id)?;
    for (reference, id) in [
        (Reference::Office, procedure.office_id),
        (Reference::Provider, procedure.provider_id),
        (Reference::ProcedureCode, procedure.procedure_code_id),
    ] {
        require_reference(db, reference, id)?;
    }
    require_plan_item_on_chart(db, procedure)?;
    if let Some(appointment_id) = procedure.appointment_id {
        plans::require_visit_on_chart(db, appointment_id, procedure.chart_id)?;
    }
    if let Some(plan_item_id) = procedure.plan_item_id {
        require_plan_item_completion(db, plan_item_id)?;
    }
    let procedure = &with_plan_item_material(db, procedure)?;
    require_alloy_on_metal(procedure.material, procedure.alloy)?;
    let fee_cents = catalog_fee(db, procedure)?;
    require_valid_region(&procedure.target)?;
    let procedure_id = new_ulid(db)?;
    procedure_lifecycle::transition(None, ProcedureEvent::Complete, &ProcedureContext)
        .map_err(procedure_refusal)?;
    let missing_tooth_override = chart_state::applied_missing_tooth_override(
        db,
        procedure.chart_id,
        Some(&procedure.target),
        chart_state::procedure_code_is_presence_mark(db, procedure.procedure_code_id)?,
        procedure.missing_tooth_override,
    )?;
    let procedure = &CompletedProcedure {
        missing_tooth_override,
        ..*procedure
    };
    let payload = completed_payload(db, procedure, fee_cents)?;
    require_code_in_force(db, procedure.procedure_code_id, procedure.service_date)?;
    append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: procedure.chart_id,
            stream_type: StreamType::Procedure,
            stream_id: &procedure_id,
            event_type: ProcedureEvent::Complete.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        COMPLETE_PROCEDURE,
        PROCEDURE_TABLE,
        &procedure_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    audit_missing_tooth_override(
        db,
        request,
        procedure.missing_tooth_override,
        PROCEDURE_TABLE,
        &procedure_id,
        &owner.patient_id,
        command_id,
    )?;
    if let Some(plan_item_id) = procedure.plan_item_id {
        plans::decline_options_after_completion(db, plan_item_id, command_id)?;
    }
    default_perio_recall_after_srp(db, &owner.patient_id, procedure.procedure_code_id)?;
    if let Some(appointment_id) = procedure.appointment_id {
        plans::link_completed_procedure(
            db,
            request,
            &plans::CompletedWork {
                appointment_id,
                procedure_id: &procedure_id,
                plan_item_id: procedure.plan_item_id,
                service_date: procedure.service_date,
                office_id: procedure.office_id,
            },
            &owner.patient_id,
            command_id,
        )?;
    }
    domain_events::append_domain_event(
        db,
        command_id,
        &NewDomainEvent {
            event_type: DomainEventType::ProcedureCompleted,
            entity_kind: PROCEDURE_TABLE,
            entity_id: &procedure_id,
            office_id: Some(procedure.office_id),
            patient_id: Some(&owner.patient_id),
            payload_json: serde_json::json!({
                "chart_id": procedure.chart_id,
                "procedure_code_id": procedure.procedure_code_id,
                "service_date": procedure.service_date.to_string(),
                "provider_id": procedure.provider_id,
                "appointment_id": procedure.appointment_id,
            })
            .to_string(),
        },
    )?;
    Ok(procedure_id)
}

fn default_perio_recall_after_srp(
    db: &Db,
    patient_id: &str,
    procedure_code_id: &str,
) -> rusqlite::Result<()> {
    let code_row: Option<(String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT code, history_kind FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((code, history_kind)) = code_row else {
        return Ok(());
    };
    if !crate::perio_rules::is_srp_code(&code, history_kind.as_deref()) {
        return Ok(());
    }
    db.conn().execute(
        "UPDATE patient \
         SET recall_interval_months = ?2, recall_kind = 'perio_maintenance' \
         WHERE id = ?1 AND recall_interval_months IS NULL AND recall_kind = 'prophy'",
        params![patient_id, crate::perio_rules::PERIO_RECALL_DEFAULT_MONTHS],
    )?;
    Ok(())
}

fn require_plan_item_on_chart(
    db: &Db,
    procedure: &CompletedProcedure,
) -> Result<(), ClinicalError> {
    let Some(plan_item_id) = procedure.plan_item_id else {
        return Ok(());
    };
    let item_chart_id = plan_item_chart(db, plan_item_id)?.ok_or(ClinicalError::UnknownPlanItem)?;
    if item_chart_id == procedure.chart_id {
        Ok(())
    } else {
        Err(ClinicalError::ItemOnAnotherChart)
    }
}

fn with_plan_item_material<'a>(
    db: &Db,
    procedure: &CompletedProcedure<'a>,
) -> Result<CompletedProcedure<'a>, ClinicalError> {
    let Some(plan_item_id) = procedure.plan_item_id else {
        return Ok(*procedure);
    };
    if procedure.material.is_some() || procedure.alloy.is_some() {
        return Err(ClinicalError::MaterialComesFromPlanItem);
    }
    let (material, alloy) =
        plan_item_material(db, plan_item_id)?.ok_or(ClinicalError::UnknownPlanItem)?;
    Ok(CompletedProcedure {
        material,
        alloy,
        ..*procedure
    })
}

pub(crate) fn require_alloy_on_metal(
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
) -> Result<(), ClinicalError> {
    if alloy.is_some() && !material.is_some_and(Material::takes_alloy) {
        Err(ClinicalError::AlloyNotAllowed)
    } else {
        Ok(())
    }
}

pub(crate) fn catalog_fee(
    db: &Db,
    procedure: &CompletedProcedure,
) -> Result<Option<i64>, ClinicalError> {
    let Some(fee_schedule_id) = chosen_fee_schedule(
        db,
        procedure.chart_id,
        procedure.provider_id,
        procedure.service_date,
    )?
    else {
        return Ok(None);
    };
    require_reference(db, Reference::FeeSchedule, &fee_schedule_id)?;
    Ok(chosen_fee_cents_on(
        db,
        procedure.chart_id,
        procedure.provider_id,
        procedure.procedure_code_id,
        procedure.office_id,
        procedure.service_date,
        procedure.service_date,
    )?)
}

pub(crate) fn record_finding_in_tx(
    db: &Db,
    finding: &RecordedFinding,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let _ = writable_chart(db, finding.chart_id)?;
    require_valid_finding(finding)?;
    let finding_id = new_ulid(db)?;
    finding_lifecycle::transition(None, FindingEvent::Record, &FindingContext)
        .map_err(finding_refusal)?;
    let missing_tooth_override = chart_state::applied_missing_tooth_override(
        db,
        finding.chart_id,
        finding.target.as_ref(),
        chart_state::finding_is_presence_mark(
            FindingType::parse(finding.finding_type).ok_or(ClinicalError::UnknownFindingType)?,
            finding.missing_reason,
        ),
        finding.missing_tooth_override,
    )?;
    let finding = &RecordedFinding {
        missing_tooth_override,
        ..*finding
    };
    let payload = finding_payload(db, finding)?;
    append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: finding.chart_id,
            stream_type: StreamType::Finding,
            stream_id: &finding_id,
            event_type: FindingEvent::Record.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(finding_id)
}

fn record(
    db: &Db,
    request: &CommandRequest,
    finding: &RecordedFinding,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let owner = writable_chart(db, finding.chart_id)?;
    require_valid_finding(finding)?;
    let finding_id = new_ulid(db)?;
    finding_lifecycle::transition(None, FindingEvent::Record, &FindingContext)
        .map_err(finding_refusal)?;
    let missing_tooth_override = chart_state::applied_missing_tooth_override(
        db,
        finding.chart_id,
        finding.target.as_ref(),
        chart_state::finding_is_presence_mark(
            FindingType::parse(finding.finding_type).ok_or(ClinicalError::UnknownFindingType)?,
            finding.missing_reason,
        ),
        finding.missing_tooth_override,
    )?;
    let finding = &RecordedFinding {
        missing_tooth_override,
        ..*finding
    };
    let payload = finding_payload(db, finding)?;
    append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: finding.chart_id,
            stream_type: StreamType::Finding,
            stream_id: &finding_id,
            event_type: FindingEvent::Record.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_FINDING,
        FINDING_TABLE,
        &finding_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    audit_missing_tooth_override(
        db,
        request,
        finding.missing_tooth_override,
        FINDING_TABLE,
        &finding_id,
        &owner.patient_id,
        command_id,
    )?;
    Ok(finding_id)
}

fn audit_missing_tooth_override(
    db: &Db,
    request: &CommandRequest,
    missing_tooth_override: Option<&str>,
    target_table: &str,
    target_id: &str,
    patient_id: &str,
    command_id: &Command,
) -> rusqlite::Result<()> {
    if missing_tooth_override.is_none() {
        return Ok(());
    }
    commands::audit_success(
        db,
        request,
        OVERRIDE_MISSING_TOOTH,
        target_table,
        target_id,
        Some(patient_id),
        command_id,
    )
}

pub(crate) fn require_valid_finding(finding: &RecordedFinding) -> Result<(), ClinicalError> {
    let finding_type =
        FindingType::parse(finding.finding_type).ok_or(ClinicalError::UnknownFindingType)?;
    if finding_type.scope() == FindingScope::Arch {
        require_arch_target(finding.target.as_ref())?;
        return require_finding_attributes(finding, finding_type);
    }
    if let Some(target) = &finding.target {
        require_valid_region(target)?;
    }
    let target = finding
        .target
        .as_ref()
        .filter(|target| target.tooth.is_some())
        .ok_or(ClinicalError::ToothTargetRequired)?;
    let has_surfaces = target.surfaces.is_some_and(|surfaces| !surfaces.is_empty());
    match finding_type.scope() {
        FindingScope::Surfaces if !has_surfaces => return Err(ClinicalError::SurfacesRequired),
        FindingScope::WholeTooth if target.surfaces.is_some() => {
            return Err(ClinicalError::SurfacesNotAllowed);
        }
        _ => {}
    }
    require_finding_attributes(finding, finding_type)
}

const ARCH_REGION_KIND: &str = "arch";
const QUADRANT_REGION_KIND: &str = "quadrant";
const SEXTANT_REGION_KIND: &str = "sextant";
const ARCH_REGIONS: [&str; 2] = ["upper", "lower"];
const QUADRANT_REGIONS: [&str; 4] = ["upper_right", "upper_left", "lower_left", "lower_right"];
const SEXTANT_REGIONS: [&str; 6] = [
    "upper_right",
    "upper_anterior",
    "upper_left",
    "lower_left",
    "lower_anterior",
    "lower_right",
];

pub(crate) fn is_quadrant_region(region: &str) -> bool {
    QUADRANT_REGIONS.contains(&region)
}

pub(crate) fn require_valid_region(target: &AnatomicalTargetInput) -> Result<(), ClinicalError> {
    let allowed: &[&str] = match target.region_kind {
        Some(ARCH_REGION_KIND) => &ARCH_REGIONS,
        Some(QUADRANT_REGION_KIND) => &QUADRANT_REGIONS,
        Some(SEXTANT_REGION_KIND) => &SEXTANT_REGIONS,
        _ => return Ok(()),
    };
    if target
        .region
        .is_some_and(|region| allowed.contains(&region))
    {
        Ok(())
    } else {
        Err(ClinicalError::InvalidRegion)
    }
}

fn require_arch_target(target: Option<&AnatomicalTargetInput>) -> Result<(), ClinicalError> {
    let is_arch = target.is_some_and(|target| {
        target.tooth.is_none()
            && target.surfaces.is_none()
            && target.region_kind == Some(ARCH_REGION_KIND)
            && target
                .region
                .is_some_and(|region| ARCH_REGIONS.contains(&region))
    });
    if is_arch {
        Ok(())
    } else {
        Err(ClinicalError::ArchTargetRequired)
    }
}

fn require_finding_attributes(
    finding: &RecordedFinding,
    finding_type: FindingType,
) -> Result<(), ClinicalError> {
    if finding.material.is_some() && !finding_type.takes_material() {
        return Err(ClinicalError::MaterialNotAllowed);
    }
    require_alloy_on_metal(finding.material, finding.alloy)?;
    if finding_type.requires_label() && finding.label.is_none_or(|label| label.trim().is_empty()) {
        return Err(ClinicalError::LabelRequired);
    }
    if finding.missing_reason.is_some() && !finding_type.takes_missing_reason() {
        return Err(ClinicalError::MissingReasonNotAllowed);
    }
    Ok(())
}

pub(crate) fn append(
    db: &Db,
    command_id: &Command,
    recorded_at: NaiveDateTime,
    event: &NewEvent,
) -> rusqlite::Result<String> {
    chart_events::append_event(db, command_id, recorded_at, event)
}

pub(crate) fn require_code_in_force(
    db: &Db,
    procedure_code_id: &str,
    service_date: NaiveDate,
) -> Result<(), ClinicalError> {
    match procedure_codes::revision_as_of(db, procedure_code_id, service_date)? {
        Some(_) => Ok(()),
        None => Err(ClinicalError::CodeNotEffective),
    }
}

pub(crate) fn completed_payload(
    db: &Db,
    procedure: &CompletedProcedure,
    fee_cents: Option<i64>,
) -> Result<String, ClinicalError> {
    require_entry_date(procedure.service_date)?;
    let practice_id: String = db
        .conn()
        .query_row(
            "SELECT patient.practice_id FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
            [procedure.chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    let edition = procedure_codes::edition_in_force(db, &practice_id, procedure.service_date)?
        .ok_or(ClinicalError::NoCodeEdition)?;
    let code_edition = edition.to_string();
    #[derive(serde::Serialize)]
    struct ProcedurePayload<'a> {
        procedure_code_id: &'a str,
        code_edition: &'a str,
        service_date: String,
        provider_id: &'a str,
        office_id: &'a str,
        fee_cents: Option<i64>,
        plan_item_id: Option<&'a str>,
        material: Option<&'a str>,
        alloy: Option<&'a str>,
        missing_tooth_override: Option<&'a str>,
        target: AnatomicalTargetInput<'a>,
    }
    Ok(crate::db::to_json(&ProcedurePayload {
        procedure_code_id: procedure.procedure_code_id,
        code_edition: &code_edition,
        service_date: crate::dates::date_text(procedure.service_date),
        provider_id: procedure.provider_id,
        office_id: procedure.office_id,
        fee_cents,
        plan_item_id: procedure.plan_item_id,
        material: procedure.material.map(Material::as_str),
        alloy: procedure.alloy.map(AlloyGrade::as_str),
        missing_tooth_override: procedure.missing_tooth_override,
        target: procedure.target,
    })?)
}

pub(crate) fn finding_payload(
    _db: &Db,
    finding: &RecordedFinding,
) -> Result<String, ClinicalError> {
    require_entry_date(finding.observed_on)?;
    #[derive(serde::Serialize)]
    struct FindingPayload<'a> {
        finding_type: &'a str,
        observed_on: String,
        material: Option<&'a str>,
        alloy: Option<&'a str>,
        label: Option<&'a str>,
        missing_reason: Option<&'a str>,
        missing_tooth_override: Option<&'a str>,
        target: Option<AnatomicalTargetInput<'a>>,
    }
    Ok(crate::db::to_json(&FindingPayload {
        finding_type: finding.finding_type,
        observed_on: crate::dates::date_text(finding.observed_on),
        material: finding.material.map(Material::as_str),
        alloy: finding.alloy.map(AlloyGrade::as_str),
        label: finding.label,
        missing_reason: finding.missing_reason.map(MissingReason::as_str),
        missing_tooth_override: finding.missing_tooth_override,
        target: finding.target,
    })?)
}

pub fn procedure_chart(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart_id FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub fn finding_chart(db: &Db, finding_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT chart_id FROM finding WHERE id = ?1",
            [finding_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn patient_of_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn procedure_code_id_of(
    db: &Db,
    chart_id: &str,
    code: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT procedurecode.id FROM procedurecode \
             JOIN patient ON patient.practice_id = procedurecode.practice_id \
             JOIN chart ON chart.patient_id = patient.id \
             WHERE chart.id = ?1 AND procedurecode.code = ?2",
            [chart_id, code],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn writable_chart(db: &Db, chart_id: &str) -> Result<ChartOwner, ClinicalError> {
    let (role, patient_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT chart.role, patient.id FROM chart \
             JOIN patient ON patient.id = chart.patient_id WHERE chart.id = ?1",
            [chart_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    if role == OFFICE_CHART_ROLE {
        Ok(ChartOwner { patient_id })
    } else {
        Err(ClinicalError::ImportedChartIsReadOnly)
    }
}

pub(crate) fn require_reference(
    db: &Db,
    reference: Reference,
    id: &str,
) -> Result<(), ClinicalError> {
    db.conn()
        .query_row(reference.existence_query(), [id], |_| Ok(()))
        .optional()?
        .ok_or(ClinicalError::UnknownReference(reference))
}

fn require_entry_date(date: NaiveDate) -> Result<(), ClinicalError> {
    if date <= crate::dates::no_date() {
        Err(ClinicalError::InvalidEntryDate)
    } else {
        Ok(())
    }
}

const LIST_CLINICAL_FINDINGS: &str = "list_clinical_findings";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClinicalFindingsQuery<'a> {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub office_id: Option<&'a str>,
    pub finding_type: Option<FindingType>,
    pub conditions_only: bool,
    pub include_perio_diagnoses: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClinicalFindingRecord {
    pub id: String,
    pub source: &'static str,
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub office_id: String,
    pub observed_on: NaiveDate,
    pub finding_type: String,
    pub label: Option<String>,
    pub status: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
}

pub fn list_clinical_findings(
    db: &Db,
    reader: &Reader,
    query: &ClinicalFindingsQuery,
) -> Result<Vec<ClinicalFindingRecord>, CommandError> {
    let target = match query.office_id {
        Some(office_id) => ReadTarget::Scope {
            table: "office",
            id: office_id,
        },
        None => ReadTarget::Query,
    };
    commands::read_at_held_offices(
        db,
        reader,
        LIST_CLINICAL_FINDINGS,
        Access {
            permission: Permission::ChartView,
            office_id: query.office_id,
        },
        target,
        |db, held| load_clinical_findings(db, reader.user_id, query, held),
    )
}

fn load_clinical_findings(
    db: &Db,
    user_id: &str,
    query: &ClinicalFindingsQuery,
    held: &BTreeSet<String>,
) -> Result<Vec<ClinicalFindingRecord>, rusqlite::Error> {
    let mut records = Vec::new();
    let mut finding_stmt = db.conn().prepare(
        "SELECT f.id, f.chart_id, p.id, per.first_name, per.last_name, p.home_office_id, \
                f.observed_on, f.finding_type, f.label, f.status, \
                t.tooth, t.surfaces, t.region_kind, t.region \
         FROM finding f \
         JOIN chart c ON c.id = f.chart_id AND c.role = 'office' \
         JOIN patient p ON p.id = c.patient_id AND p.record_state = ?4 \
         JOIN person per ON per.id = p.person_id AND per.record_state = ?4 \
         LEFT JOIN anatomical_target t ON t.finding_id = f.id \
         WHERE f.status <> ?1 \
           AND f.observed_on >= ?2 \
           AND f.observed_on <= ?3 \
         ORDER BY f.observed_on DESC, f.recorded_at DESC, f.id",
    )?;
    let finding_rows = finding_stmt.query_map(
        params![
            FindingState::EnteredInError.as_str(),
            SqlDate(query.from),
            SqlDate(query.to),
            ACTIVE_RECORD_STATE,
        ],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, SqlDate>(6)?.0,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, Option<String>>(12)?,
                row.get::<_, Option<String>>(13)?,
            ))
        },
    )?;
    for row in finding_rows {
        let (
            id,
            chart_id,
            patient_id,
            first_name,
            last_name,
            office_id,
            observed_on,
            finding_type,
            label,
            status,
            tooth,
            surfaces,
            region_kind,
            region,
        ) = row?;
        if !held.contains(&office_id) {
            continue;
        }
        if query.office_id.is_some_and(|o| o != office_id) {
            continue;
        }
        let parsed_type = FindingType::parse(&finding_type);
        if let Some(filter_type) = query.finding_type
            && parsed_type != Some(filter_type)
        {
            continue;
        }
        if query.conditions_only
            && query.finding_type.is_none()
            && !parsed_type.is_some_and(|ft| ft.chart_state() == ChartState::Condition)
        {
            continue;
        }
        records.push(ClinicalFindingRecord {
            id,
            source: "finding",
            chart_id,
            patient_id,
            patient_name: display_name(&first_name, &last_name),
            office_id,
            observed_on,
            finding_type,
            label,
            status,
            tooth,
            surfaces,
            region_kind,
            region,
        });
    }

    if query.include_perio_diagnoses && query.finding_type.is_none() {
        let mut perio_stmt = db.conn().prepare(
            "SELECT e.id, e.chart_id, p.id, per.first_name, per.last_name, p.home_office_id, \
                    e.exam_on, e.stage, e.grade, e.status \
             FROM perio_exam e \
             JOIN chart c ON c.id = e.chart_id AND c.role = 'office' \
             JOIN patient p ON p.id = c.patient_id AND p.record_state = ?4 \
             JOIN person per ON per.id = p.person_id AND per.record_state = ?4 \
             WHERE e.status <> ?1 \
               AND e.stage IS NOT NULL \
               AND e.exam_on >= ?2 \
               AND e.exam_on <= ?3 \
             ORDER BY e.exam_on DESC, e.recorded_at DESC, e.id",
        )?;
        let perio_rows = perio_stmt.query_map(
            params![
                ExamState::ENTERED_IN_ERROR,
                SqlDate(query.from),
                SqlDate(query.to),
                ACTIVE_RECORD_STATE,
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, SqlDate>(6)?.0,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, String>(9)?,
                ))
            },
        )?;
        for row in perio_rows {
            let (
                id,
                chart_id,
                patient_id,
                first_name,
                last_name,
                office_id,
                observed_on,
                stage,
                grade,
                status,
            ) = row?;
            if !held.contains(&office_id) {
                continue;
            }
            if query.office_id.is_some_and(|o| o != office_id) {
                continue;
            }
            let numeral = match stage {
                1 => "I",
                2 => "II",
                3 => "III",
                4 => "IV",
                _ => "?",
            };
            let stage_label = match grade.as_deref() {
                Some(g) => format!("Periodontitis Stage {numeral} Grade {g}"),
                None => format!("Periodontitis Stage {numeral}"),
            };
            records.push(ClinicalFindingRecord {
                id,
                source: "perio_diagnosis",
                chart_id,
                patient_id,
                patient_name: display_name(&first_name, &last_name),
                office_id,
                observed_on,
                finding_type: "perio_diagnosis".to_string(),
                label: Some(stage_label),
                status,
                tooth: None,
                surfaces: None,
                region_kind: Some("whole_mouth".to_string()),
                region: None,
            });
        }
    }

    records.sort_by(|left, right| {
        right
            .observed_on
            .cmp(&left.observed_on)
            .then_with(|| left.id.cmp(&right.id))
    });
    for record in &records {
        let table = if record.source == "perio_diagnosis" {
            "perio_exam"
        } else {
            "finding"
        };
        commands::audit_read_once(
            db,
            user_id,
            LIST_CLINICAL_FINDINGS,
            table,
            &record.id,
            &record.patient_id,
        )?;
    }
    Ok(records)
}
