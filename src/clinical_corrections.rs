use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, CreatedStream, NewEvent, StreamType, UndoableEvent};
use crate::chart_state;
use crate::claims;
use crate::clinical::finding_lifecycle::FindingEvent;
use crate::clinical::procedure_lifecycle::ProcedureEvent;
use crate::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding, Reference,
    SCHEMA_VERSION, TargetProjection,
};
use crate::code_anatomy::{self, CodeAnatomyWarning};
use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::{date_text, parse_date};
use crate::db::Db;
use crate::finding_types::{AlloyGrade, Material, MissingReason};
use crate::journal;
use crate::perio;
use crate::perio::exam_lifecycle::ExamEvent;
use crate::permissions::{Access, Original, Permission};

const REVISE_PROCEDURE: &str = "revise_procedure";
const REVISE_FINDING: &str = "revise_finding";
const REVISE_MISSING_REASON: &str = "revise_missing_reason";
const ENTER_IN_ERROR: &str = "enter_in_error";
const RESOLVE_FINDING: &str = "resolve_finding";
const UNDO: &str = "undo";
const CLINICAL_STREAMS: [StreamType; 3] = [
    StreamType::Procedure,
    StreamType::Finding,
    StreamType::PerioExam,
];
const CREATED_WITHOUT_PERIO: [StreamType; 2] = [StreamType::Procedure, StreamType::Finding];
const CORRECT_CHART: Access = Access {
    permission: Permission::ChartCorrectOwn,
    office_id: None,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisedProcedure<'a> {
    pub procedure_id: &'a str,
    pub procedure_code_id: &'a str,
    pub service_date: NaiveDate,
    pub provider_id: &'a str,
    pub office_id: &'a str,
    pub target: AnatomicalTargetInput<'a>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub reason: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisedFinding<'a> {
    pub finding_id: &'a str,
    pub finding_type: &'a str,
    pub observed_on: NaiveDate,
    pub target: Option<AnatomicalTargetInput<'a>>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub label: Option<&'a str>,
    pub missing_reason: Option<MissingReason>,
    pub reason: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClinicalStream<'a> {
    Procedure(&'a str),
    Finding(&'a str),
    PerioExam(&'a str),
}

impl<'a> ClinicalStream<'a> {
    fn id(self) -> &'a str {
        match self {
            ClinicalStream::Procedure(id)
            | ClinicalStream::Finding(id)
            | ClinicalStream::PerioExam(id) => id,
        }
    }

    fn stream_type(self) -> StreamType {
        match self {
            ClinicalStream::Procedure(_) => StreamType::Procedure,
            ClinicalStream::Finding(_) => StreamType::Finding,
            ClinicalStream::PerioExam(_) => StreamType::PerioExam,
        }
    }

    fn table(self) -> &'static str {
        self.stream_type().as_str()
    }

    fn original(self) -> Original<'a> {
        Original::ChartStream {
            stream_type: self.table(),
            stream_id: self.id(),
        }
    }

    fn unknown(self) -> ClinicalError {
        match self {
            ClinicalStream::Procedure(_) => ClinicalError::UnknownProcedure,
            ClinicalStream::Finding(_) => ClinicalError::UnknownFinding,
            ClinicalStream::PerioExam(_) => ClinicalError::UnknownPerioExam,
        }
    }
}

impl CreatedStream {
    fn stream(&self) -> ClinicalStream<'_> {
        if self.stream_type == StreamType::Procedure.as_str() {
            ClinicalStream::Procedure(&self.stream_id)
        } else if self.stream_type == StreamType::Finding.as_str() {
            ClinicalStream::Finding(&self.stream_id)
        } else {
            ClinicalStream::PerioExam(&self.stream_id)
        }
    }
}

pub fn revise_procedure(
    db: &Db,
    request: &CommandRequest,
    revision: &RevisedProcedure,
) -> Result<Vec<CodeAnatomyWarning>, CommandError> {
    let stream = ClinicalStream::Procedure(revision.procedure_id);
    let patient_id = patient_of_stream(db, stream)?;
    commands::run_on_original(
        db,
        REVISE_PROCEDURE,
        request,
        &[CORRECT_CHART],
        stream.original(),
        patient_id.as_deref(),
        |db, command_id| write_procedure_revision(db, request, revision, command_id),
    )?;
    Ok(code_anatomy::check(
        db,
        revision.procedure_code_id,
        Some(&revision.target),
    )?)
}

pub fn revise_procedure_target(
    db: &Db,
    request: &CommandRequest,
    procedure_id: &str,
    code: Option<&str>,
    target: AnatomicalTargetInput,
    reason: &str,
) -> Result<Vec<CodeAnatomyWarning>, CommandError> {
    let stream = ClinicalStream::Procedure(procedure_id);
    let patient_id = patient_of_stream(db, stream)?;
    commands::run_on_original(
        db,
        REVISE_PROCEDURE,
        request,
        &[CORRECT_CHART],
        stream.original(),
        patient_id.as_deref(),
        |db, command_id| {
            let current = clinical::load_procedure(db, procedure_id)?
                .ok_or(ClinicalError::UnknownProcedure)?;
            let service_date = parse_date(&current.service_date).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(
                    0,
                    "service_date".to_string(),
                    rusqlite::types::Type::Text,
                )
            })?;
            let procedure_code_id = match code {
                Some(code) => clinical::procedure_code_id_of(db, &current.chart_id, code)?
                    .ok_or(ClinicalError::UnknownReference(Reference::ProcedureCode))?,
                None => current.procedure_code_id.clone(),
            };
            let revision = RevisedProcedure {
                procedure_id,
                procedure_code_id: &procedure_code_id,
                service_date,
                provider_id: &current.provider_id,
                office_id: &current.office_id,
                target,
                material: current.material.as_deref().and_then(Material::parse),
                alloy: current.alloy.as_deref().and_then(AlloyGrade::parse),
                reason,
            };
            write_procedure_revision(db, request, &revision, command_id)
        },
    )?;
    let current =
        clinical::load_procedure(db, procedure_id)?.ok_or(ClinicalError::UnknownProcedure)?;
    Ok(code_anatomy::check(
        db,
        &current.procedure_code_id,
        Some(&target),
    )?)
}

fn require_target_shape(target: &AnatomicalTargetInput<'_>) -> Result<(), ClinicalError> {
    if target.tooth.is_some() == target.region_kind.is_some() {
        return Err(ClinicalError::ExactlyOneToothOrRegion);
    }
    if target.surfaces.is_some() && target.tooth.is_none() {
        return Err(ClinicalError::SurfacesWithoutTooth);
    }
    if target
        .region_kind
        .is_some_and(|kind| !matches!(kind, "arch" | "quadrant" | "sextant" | "whole_mouth"))
    {
        return Err(ClinicalError::InvalidRegion);
    }
    if matches!(target.region_kind, Some("arch" | "quadrant" | "sextant"))
        && target.region.is_none()
    {
        return Err(ClinicalError::RegionNameRequired);
    }
    if target.region.is_some() && matches!(target.region_kind, None | Some("whole_mouth")) {
        return Err(ClinicalError::RegionNameNotAllowed);
    }
    if target.numbering_system.is_none() && target.region_kind != Some("whole_mouth") {
        return Err(ClinicalError::NumberingSystemRequired);
    }
    Ok(())
}

pub fn revise_finding(
    db: &Db,
    request: &CommandRequest,
    revision: &RevisedFinding,
) -> Result<String, CommandError> {
    let stream = ClinicalStream::Finding(revision.finding_id);
    let patient_id = patient_of_stream(db, stream)?;
    commands::run_on_original(
        db,
        REVISE_FINDING,
        request,
        &[CORRECT_CHART],
        stream.original(),
        patient_id.as_deref(),
        |db, command_id| write_finding_revision(db, request, revision, command_id, REVISE_FINDING),
    )
}

const PROCEDURE_CAUSES: [MissingReason; 5] = [
    MissingReason::Periodontal,
    MissingReason::Caries,
    MissingReason::Trauma,
    MissingReason::Unknown,
    MissingReason::Other,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CauseSubject<'a> {
    Finding(&'a str),
    Procedure(&'a str),
}

impl<'a> CauseSubject<'a> {
    pub fn named(
        finding_id: Option<&'a str>,
        procedure_id: Option<&'a str>,
    ) -> Result<Self, ClinicalError> {
        match (finding_id, procedure_id) {
            (Some(id), None) => Ok(CauseSubject::Finding(id)),
            (None, Some(id)) => Ok(CauseSubject::Procedure(id)),
            _ => Err(ClinicalError::CauseNeedsOneEntry),
        }
    }

    fn stream(self) -> ClinicalStream<'a> {
        match self {
            CauseSubject::Finding(id) => ClinicalStream::Finding(id),
            CauseSubject::Procedure(id) => ClinicalStream::Procedure(id),
        }
    }
}

pub fn revise_missing_reason(
    db: &Db,
    request: &CommandRequest,
    finding_id: Option<&str>,
    procedure_id: Option<&str>,
    missing_reason: MissingReason,
    reason: &str,
) -> Result<String, CommandError> {
    let subject = match CauseSubject::named(finding_id, procedure_id) {
        Ok(subject) => subject,
        Err(refusal) => {
            return commands::run_refusable(
                db,
                REVISE_MISSING_REASON,
                request,
                CORRECT_CHART,
                None,
                |_, _| Err::<String, _>(refusal),
            );
        }
    };
    let stream = subject.stream();
    let patient_id = patient_of_stream(db, stream)?;
    commands::run_on_original(
        db,
        REVISE_MISSING_REASON,
        request,
        &[CORRECT_CHART],
        stream.original(),
        patient_id.as_deref(),
        |db, command_id| match subject {
            CauseSubject::Finding(finding_id) => {
                write_finding_cause(db, request, finding_id, missing_reason, reason, command_id)
            }
            CauseSubject::Procedure(procedure_id) => write_procedure_cause(
                db,
                request,
                procedure_id,
                missing_reason,
                reason,
                command_id,
            ),
        },
    )
}

fn write_finding_cause(
    db: &Db,
    request: &CommandRequest,
    finding_id: &str,
    missing_reason: MissingReason,
    reason: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let current = clinical::load_finding(db, finding_id)?.ok_or(ClinicalError::UnknownFinding)?;
    let observed_on = parse_date(&current.observed_on).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(
            0,
            "observed_on".to_string(),
            rusqlite::types::Type::Text,
        )
    })?;
    let revision = RevisedFinding {
        finding_id,
        finding_type: &current.finding_type,
        observed_on,
        target: current.targets.first().map(TargetProjection::place),
        material: current.material.as_deref().and_then(Material::parse),
        alloy: current.alloy.as_deref().and_then(AlloyGrade::parse),
        label: current.label.as_deref(),
        missing_reason: Some(missing_reason),
        reason,
    };
    write_finding_revision(db, request, &revision, command_id, REVISE_MISSING_REASON)
}

fn write_procedure_cause(
    db: &Db,
    request: &CommandRequest,
    procedure_id: &str,
    missing_reason: MissingReason,
    reason: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    require_reason(reason)?;
    if !PROCEDURE_CAUSES.contains(&missing_reason) {
        return Err(ClinicalError::CauseNotOfferedForExtraction);
    }
    let current =
        clinical::load_procedure(db, procedure_id)?.ok_or(ClinicalError::UnknownProcedure)?;
    clinical::require_procedure_event(&current.status, ProcedureEvent::ReviseCause)?;
    let owner = clinical::writable_chart(db, &current.chart_id)?;
    let is_extraction = chart_state::procedure_code_is_extraction(db, &current.procedure_code_id)?;
    if !chart_state::procedure_event_allowed_for_kind(ProcedureEvent::ReviseCause, is_extraction) {
        return Err(ClinicalError::CauseNeedsExtraction);
    }
    #[derive(serde::Serialize)]
    struct ReviseCausePayload<'a> {
        missing_reason: &'a str,
        reason: &'a str,
    }
    let payload = crate::db::to_json(&ReviseCausePayload {
        missing_reason: missing_reason.as_str(),
        reason,
    })?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &current.chart_id,
            stream_type: StreamType::Procedure,
            stream_id: procedure_id,
            event_type: ProcedureEvent::ReviseCause.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        REVISE_MISSING_REASON,
        StreamType::Procedure.as_str(),
        procedure_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(procedure_id.to_string())
}

pub fn enter_in_error(
    db: &Db,
    request: &CommandRequest,
    stream: ClinicalStream,
    reason: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_stream(db, stream)?;
    commands::run_on_original(
        db,
        ENTER_IN_ERROR,
        request,
        &[CORRECT_CHART],
        stream.original(),
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            require_reason(reason)?;
            let payload = reason_payload(db, reason, None)?;
            mark_entered_in_error(db, request, command_id, ENTER_IN_ERROR, stream, &payload)?;
            Ok(stream.id().to_string())
        },
    )
}

pub fn resolve_finding(
    db: &Db,
    request: &CommandRequest,
    finding_id: &str,
    resolved_on: NaiveDate,
    reason: Option<&str>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_stream(db, ClinicalStream::Finding(finding_id))?;
    commands::run_refusable(
        db,
        RESOLVE_FINDING,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_resolution(db, request, finding_id, resolved_on, reason, command_id),
    )
}

pub fn undo(
    db: &Db,
    request: &CommandRequest,
    undone_command_id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_command(db, undone_command_id)?;
    commands::run_on_original(
        db,
        UNDO,
        request,
        &[CORRECT_CHART],
        Original::ChartCommand(undone_command_id),
        patient_id.as_deref(),
        |db, command_id| write_undo(db, request, undone_command_id, reason, command_id),
    )
}

fn require_code_in_force(
    db: &Db,
    current: &clinical::ProcedureProjection,
    revision: &RevisedProcedure,
) -> Result<(), CommandError> {
    if revision.procedure_code_id == current.procedure_code_id {
        return Ok(());
    }
    clinical::require_code_in_force(db, revision.procedure_code_id, revision.service_date)?;
    Ok(())
}

fn write_procedure_revision(
    db: &Db,
    request: &CommandRequest,
    revision: &RevisedProcedure,
    command_id: &Command,
) -> Result<String, CommandError> {
    require_target_shape(&revision.target)?;
    require_reason(revision.reason)?;
    clinical::require_alloy_on_metal(revision.material, revision.alloy)?;
    let procedure_id = revision.procedure_id;
    let current =
        clinical::load_procedure(db, procedure_id)?.ok_or(ClinicalError::UnknownProcedure)?;
    clinical::require_procedure_event(&current.status, ProcedureEvent::Revise)?;
    let owner = clinical::writable_chart(db, &current.chart_id)?;
    for (reference, id) in [
        (Reference::Office, revision.office_id),
        (Reference::Provider, revision.provider_id),
        (Reference::ProcedureCode, revision.procedure_code_id),
    ] {
        clinical::require_reference(db, reference, id)?;
    }
    require_no_submitted_claim(db, procedure_id)?;
    let money_stands = journal::standing_money_on_procedure(db, procedure_id)
        .map_err(ClinicalError::from)?
        .posted;
    if money_stands && fee_inputs_changed(&current, revision) {
        return Err(ClinicalError::ProcedureMoneyFieldChanged.into());
    }
    require_code_in_force(db, &current, revision)?;
    let plan_item_id = chart_events::procedure::linked_plan_item(db, procedure_id)?;
    let revised = CompletedProcedure {
        chart_id: &current.chart_id,
        procedure_code_id: revision.procedure_code_id,
        service_date: revision.service_date,
        provider_id: revision.provider_id,
        office_id: revision.office_id,
        target: revision.target,
        plan_item_id: plan_item_id.as_deref(),
        material: revision.material,
        alloy: revision.alloy,
        missing_tooth_override: None,
        appointment_id: None,
    };
    let fee_cents = if money_stands {
        current.fee_cents
    } else {
        clinical::catalog_fee(db, &revised)?
    };
    clinical::require_valid_region(&revision.target)?;
    let payload = with_reason(
        db,
        &clinical::completed_payload(db, &revised, fee_cents)?,
        revision.reason,
    )?;
    append_revision(
        db,
        command_id,
        ClinicalStream::Procedure(procedure_id),
        &current.chart_id,
        &payload,
    )?;
    claims::refreeze_line(db, command_id, procedure_id)?;
    commands::audit_success(
        db,
        request,
        REVISE_PROCEDURE,
        StreamType::Procedure.as_str(),
        procedure_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(procedure_id.to_string())
}

fn write_finding_revision(
    db: &Db,
    request: &CommandRequest,
    revision: &RevisedFinding,
    command_id: &Command,
    operation: &str,
) -> Result<String, ClinicalError> {
    require_reason(revision.reason)?;
    let finding_id = revision.finding_id;
    let current = clinical::load_finding(db, finding_id)?.ok_or(ClinicalError::UnknownFinding)?;
    clinical::require_finding_event(&current.status, FindingEvent::Revise)?;
    let owner = clinical::writable_chart(db, &current.chart_id)?;
    let revised = RecordedFinding {
        chart_id: &current.chart_id,
        finding_type: revision.finding_type,
        observed_on: revision.observed_on,
        target: revision.target,
        material: revision.material,
        alloy: revision.alloy,
        label: revision.label,
        missing_reason: revision.missing_reason,
        missing_tooth_override: None,
    };
    clinical::require_valid_finding(&revised)?;
    let payload = with_reason(
        db,
        &clinical::finding_payload(db, &revised)?,
        revision.reason,
    )?;
    append_revision(
        db,
        command_id,
        ClinicalStream::Finding(finding_id),
        &current.chart_id,
        &payload,
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        StreamType::Finding.as_str(),
        finding_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(finding_id.to_string())
}

fn write_resolution(
    db: &Db,
    request: &CommandRequest,
    finding_id: &str,
    resolved_on: NaiveDate,
    reason: Option<&str>,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let current = clinical::load_finding(db, finding_id)?.ok_or(ClinicalError::UnknownFinding)?;
    clinical::require_finding_event(&current.status, FindingEvent::Resolve)?;
    let owner = clinical::writable_chart(db, &current.chart_id)?;
    #[derive(serde::Serialize)]
    struct ResolvePayload<'a> {
        resolved_on: String,
        reason: Option<&'a str>,
    }
    let payload = crate::db::to_json(&ResolvePayload {
        resolved_on: crate::dates::date_text(resolved_on),
        reason,
    })?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &current.chart_id,
            stream_type: StreamType::Finding,
            stream_id: finding_id,
            event_type: FindingEvent::Resolve.as_str(),
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        RESOLVE_FINDING,
        StreamType::Finding.as_str(),
        finding_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(finding_id.to_string())
}

fn write_undo(
    db: &Db,
    request: &CommandRequest,
    undone_command_id: &str,
    reason: &str,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    require_reason(reason)?;
    let targets = undo_targets(db, undone_command_id)?;
    if let Err(UndoRefusal::Clinical(error)) =
        screen_undo(db, request.user_id, undone_command_id, &targets)?
    {
        return Err(error);
    }
    let payload = reason_payload(db, reason, Some(undone_command_id))?;
    for stream in &targets.created {
        record_entered_in_error(db, request, command_id, UNDO, stream.stream(), &payload)?;
    }
    for readings in &targets.added {
        perio::undo_readings(db, request, command_id, UNDO, readings, &payload)?;
    }
    Ok(undone_command_id.to_string())
}

struct UndoTargets {
    created: Vec<CreatedStream>,
    added: Vec<UndoableEvent>,
}

fn undo_targets(db: &Db, command_id: &str) -> Result<UndoTargets, ClinicalError> {
    let created = created_streams(db, command_id)?;
    let added = readings_added_by(db, command_id)?;
    if created.is_empty() && added.is_empty() {
        return Err(ClinicalError::CommandCreatedNoClinicalStream);
    }
    perio::require_carry_undoable(db, &created)?;
    perio::require_recordings_unfinished(db, &created)?;
    for stream in created.iter().filter(|stream| stream.changed_after_command) {
        let entered_in_error = stream_state(db, stream.stream())?
            .is_some_and(|(_, status)| status == clinical::ENTERED_IN_ERROR_STATUS);
        if entered_in_error {
            return Err(ClinicalError::EntryEnteredInError);
        }
        if let ClinicalStream::Procedure(procedure_id) = stream.stream() {
            require_no_standing_money(db, procedure_id)?;
            require_no_active_claim(db, procedure_id)?;
        }
    }
    if created.iter().any(|stream| stream.changed_after_command) {
        return Err(ClinicalError::StreamChangedAfterCommand);
    }
    perio::require_readings_undo(db, &added)?;
    Ok(UndoTargets { created, added })
}

enum UndoRefusal {
    Clinical(ClinicalError),
    ReaderBlocked,
}

fn undo_precheck(
    db: &Db,
    reader_id: &str,
    command_id: &str,
) -> Result<Result<UndoTargets, UndoRefusal>, ClinicalError> {
    let targets = match undo_targets(db, command_id) {
        Ok(targets) => targets,
        Err(error) => return domain_refusal(error),
    };
    match screen_undo(db, reader_id, command_id, &targets)? {
        Ok(()) => Ok(Ok(targets)),
        Err(refusal) => Ok(Err(refusal)),
    }
}

fn screen_undo(
    db: &Db,
    reader_id: &str,
    command_id: &str,
    targets: &UndoTargets,
) -> Result<Result<(), UndoRefusal>, ClinicalError> {
    for created in &targets.created {
        let stream = created.stream();
        let Some((chart_id, status)) = stream_state(db, stream)? else {
            return domain_refusal(stream.unknown());
        };
        if !matches!(stream, ClinicalStream::PerioExam(_))
            && let Err(error) = refuse_entered_in_error(stream, &status)
        {
            return domain_refusal(error);
        }
        if let Err(error) = clinical::writable_chart(db, &chart_id) {
            return domain_refusal(error);
        }
        if let ClinicalStream::Procedure(procedure_id) = stream {
            if let Err(error) = require_no_standing_money(db, procedure_id) {
                return domain_refusal(error);
            }
            if let Err(error) = require_no_active_claim(db, procedure_id) {
                return domain_refusal(error);
            }
        }
    }
    for readings in &targets.added {
        let stream = ClinicalStream::PerioExam(&readings.stream_id);
        let Some((chart_id, _)) = stream_state(db, stream)? else {
            return domain_refusal(ClinicalError::UnknownPerioExam);
        };
        if let Err(error) = clinical::writable_chart(db, &chart_id) {
            return domain_refusal(error);
        }
    }
    if !reader_may_undo(db, reader_id, command_id)? {
        return Ok(Err(UndoRefusal::ReaderBlocked));
    }
    Ok(Ok(()))
}

fn domain_refusal<T>(error: ClinicalError) -> Result<Result<T, UndoRefusal>, ClinicalError> {
    match error {
        ClinicalError::Database(_) | ClinicalError::Zone(_) => Err(error),
        other => Ok(Err(UndoRefusal::Clinical(other))),
    }
}

#[derive(Debug)]
pub enum UndoBlock {
    Reader,
    Clinical(ClinicalError),
}

pub fn undo_block(
    db: &Db,
    reader_id: &str,
    command_id: &str,
) -> Result<Option<UndoBlock>, ClinicalError> {
    if !reader_may_undo(db, reader_id, command_id)? {
        return Ok(Some(UndoBlock::Reader));
    }
    Ok(match undo_precheck(db, reader_id, command_id)? {
        Ok(_) => None,
        Err(UndoRefusal::Clinical(error)) => Some(UndoBlock::Clinical(error)),
        Err(UndoRefusal::ReaderBlocked) => Some(UndoBlock::Reader),
    })
}

fn reader_may_undo(db: &Db, reader_id: &str, command_id: &str) -> Result<bool, ClinicalError> {
    Ok(crate::permissions::missing_on_original(
        db,
        reader_id,
        &CORRECT_CHART,
        Original::ChartCommand(command_id),
    )?
    .is_none())
}

pub fn reader_can_undo_creating_command(
    db: &Db,
    reader_id: &str,
    command_id: &str,
) -> Result<bool, ClinicalError> {
    Ok(undo_precheck(db, reader_id, command_id)?.is_ok())
}

fn mark_entered_in_error(
    db: &Db,
    request: &CommandRequest,
    command_id: &Command,
    operation: &str,
    stream: ClinicalStream,
    payload: &str,
) -> Result<(), CommandError> {
    let (chart_id, status) = stream_state(db, stream)?.ok_or_else(|| stream.unknown())?;
    match stream {
        ClinicalStream::PerioExam(exam_id) => {
            perio::require_enter_in_error_allowed(db, exam_id)?;
        }
        ClinicalStream::Procedure(_) => {
            clinical::require_procedure_event(&status, ProcedureEvent::EnterInError)?;
        }
        ClinicalStream::Finding(_) => {
            clinical::require_finding_event(&status, FindingEvent::EnterInError)?;
        }
    }
    clinical::writable_chart(db, &chart_id)?;
    if let ClinicalStream::Procedure(procedure_id) = stream {
        require_no_standing_money(db, procedure_id)?;
        require_no_active_claim(db, procedure_id)?;
    }
    record_entered_in_error(db, request, command_id, operation, stream, payload)?;
    Ok(())
}

fn record_entered_in_error(
    db: &Db,
    request: &CommandRequest,
    command_id: &Command,
    operation: &str,
    stream: ClinicalStream,
    payload: &str,
) -> Result<(), ClinicalError> {
    let (chart_id, status) = stream_state(db, stream)?.ok_or_else(|| stream.unknown())?;
    refuse_entered_in_error(stream, &status)?;
    let owner = clinical::writable_chart(db, &chart_id)?;
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &chart_id,
            stream_type: stream.stream_type(),
            stream_id: stream.id(),
            event_type: entered_in_error_event(stream),
            schema_version: SCHEMA_VERSION,
            payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        stream.table(),
        stream.id(),
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(())
}

fn append_revision(
    db: &Db,
    command_id: &Command,
    stream: ClinicalStream,
    chart_id: &str,
    payload: &str,
) -> rusqlite::Result<String> {
    clinical::append(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id,
            stream_type: stream.stream_type(),
            stream_id: stream.id(),
            event_type: revised_event(stream),
            schema_version: SCHEMA_VERSION,
            payload,
        },
    )
}

pub(crate) fn require_reason(reason: &str) -> Result<(), ClinicalError> {
    if reason.trim().is_empty() {
        Err(ClinicalError::ReasonRequired)
    } else {
        Ok(())
    }
}

fn entered_in_error_event(stream: ClinicalStream) -> &'static str {
    match stream {
        ClinicalStream::Procedure(_) => ProcedureEvent::EnterInError.as_str(),
        ClinicalStream::Finding(_) => FindingEvent::EnterInError.as_str(),
        ClinicalStream::PerioExam(_) => ExamEvent::EnterInError.as_str(),
    }
}

fn revised_event(stream: ClinicalStream) -> &'static str {
    match stream {
        ClinicalStream::Procedure(_) => ProcedureEvent::Revise.as_str(),
        ClinicalStream::Finding(_) => FindingEvent::Revise.as_str(),
        ClinicalStream::PerioExam(_) => ExamEvent::Revise.as_str(),
    }
}

fn refuse_entered_in_error(stream: ClinicalStream, status: &str) -> Result<(), ClinicalError> {
    match stream {
        ClinicalStream::PerioExam(_) => Ok(()),
        ClinicalStream::Procedure(_) => {
            clinical::require_procedure_event(status, ProcedureEvent::EnterInError).map(drop)
        }
        ClinicalStream::Finding(_) => {
            clinical::require_finding_event(status, FindingEvent::EnterInError).map(drop)
        }
    }
}

fn fee_inputs_changed(
    current: &clinical::ProcedureProjection,
    revision: &RevisedProcedure,
) -> bool {
    revision.procedure_code_id != current.procedure_code_id
        || date_text(revision.service_date) != current.service_date
        || revision.provider_id != current.provider_id
        || revision.office_id != current.office_id
}

fn require_no_standing_money(db: &Db, procedure_id: &str) -> Result<(), ClinicalError> {
    if journal::standing_money_on_procedure(db, procedure_id)?.posted {
        Err(ClinicalError::ProcedureHasPostedMoney)
    } else {
        Ok(())
    }
}

fn require_no_submitted_claim(db: &Db, procedure_id: &str) -> Result<(), ClinicalError> {
    if claims::procedure_on_submitted_claim(db, procedure_id)? {
        Err(ClinicalError::ProcedureOnSubmittedClaim)
    } else {
        Ok(())
    }
}

fn require_no_active_claim(db: &Db, procedure_id: &str) -> Result<(), ClinicalError> {
    if claims::procedure_on_submitted_claim(db, procedure_id)? {
        Err(ClinicalError::ProcedureOnSubmittedClaim)
    } else if claims::procedure_on_active_claim(db, procedure_id)? {
        Err(ClinicalError::ProcedureOnDraftClaim)
    } else {
        Ok(())
    }
}

fn stream_state(db: &Db, stream: ClinicalStream) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT chart_id, status FROM {table} WHERE id = ?1",
                table = stream.table()
            ),
            [stream.id()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn patient_of_stream(db: &Db, stream: ClinicalStream) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT chart.patient_id FROM {table} \
                 JOIN chart ON chart.id = {table}.chart_id WHERE {table}.id = ?1",
                table = stream.table()
            ),
            [stream.id()],
            |row| row.get(0),
        )
        .optional()
}

fn patient_of_command(db: &Db, command_id: &str) -> rusqlite::Result<Option<String>> {
    chart_events::patient_charted_by(db, command_id, &CLINICAL_STREAMS)
}

fn created_streams(db: &Db, command_id: &str) -> rusqlite::Result<Vec<CreatedStream>> {
    let mut created = chart_events::streams_created_by(db, command_id, &CREATED_WITHOUT_PERIO)?;
    created.extend(perio::exams_created_by(db, command_id)?);
    created.sort_by(|left, right| {
        (&left.stream_type, &left.stream_id).cmp(&(&right.stream_type, &right.stream_id))
    });
    Ok(created)
}

fn readings_added_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<UndoableEvent>> {
    perio::readings_of_command(db, command_id)
}

fn with_reason(db: &Db, payload: &str, reason: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_set(?1, '$.reason', ?2)",
        params![payload, reason],
        |row| row.get(0),
    )
}

fn reason_payload(
    db: &Db,
    reason: &str,
    undone_command_id: Option<&str>,
) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT CASE WHEN ?2 IS NULL THEN json_object('reason', ?1) \
                ELSE json_object('reason', ?1, 'undone_command_id', ?2) END",
        params![reason, undone_command_id],
        |row| row.get(0),
    )
}
