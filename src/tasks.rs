use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
pub use prakari_rules::task_lifecycle::{
    CREATED_EVENT_TYPE, TaskAction, TaskEntityKind, TaskEvent, TaskPriority, TaskRefusal,
    TaskState, allowed_actions, transition,
};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, date_text, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::patient_merge;
use crate::patients::display_name;
use crate::permissions::{self, Access, Permission};
use prakari_rules::patient_record_lifecycle::ACTIVE_RECORD_STATE;

pub const CREATE_STAFF_TASK: &str = "create_staff_task";
pub const ASSIGN_STAFF_TASK: &str = "assign_staff_task";
pub const SNOOZE_STAFF_TASK: &str = "snooze_staff_task";
pub const REOPEN_STAFF_TASK: &str = "reopen_staff_task";
pub const COMPLETE_STAFF_TASK: &str = "complete_staff_task";
pub const CANCEL_STAFF_TASK: &str = "cancel_staff_task";
pub const LIST_TASKS: &str = "list_tasks";
pub const LIST_PATIENT_TASKS: &str = "list_patient_tasks";
pub const GET_TASK: &str = "get_task";

const STAFF_TASK_TABLE: &str = "staff_task";
const PATIENT_TABLE: &str = "patient";
const OFFICE_SCOPE: &str = "office";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewStaffTask<'a> {
    pub office_id: &'a str,
    pub patient_id: Option<&'a str>,
    pub entity_kind: TaskEntityKind,
    pub entity_id: Option<&'a str>,
    pub title: &'a str,
    pub notes: Option<&'a str>,
    pub priority: TaskPriority,
    pub assigned_user_id: Option<&'a str>,
    pub assigned_role_id: Option<&'a str>,
    pub due_on: Option<SqlDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskAssignment<'a> {
    pub assigned_user_id: Option<&'a str>,
    pub assigned_role_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TaskFilter<'a> {
    pub mine: bool,
    pub unassigned: bool,
    pub role_id: Option<&'a str>,
    pub office_id: Option<&'a str>,
    pub patient_id: Option<&'a str>,
    pub status: Option<TaskState>,
    pub overdue_only: bool,
    pub due_on_or_before: Option<SqlDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffTaskView {
    pub id: String,
    pub practice_id: String,
    pub office_id: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub entity_kind: TaskEntityKind,
    pub entity_id: Option<String>,
    pub title: String,
    pub notes: Option<String>,
    pub priority: TaskPriority,
    pub status: TaskState,
    pub actionable: bool,
    pub overdue: bool,
    pub assigned_user_id: Option<String>,
    pub assigned_user_name: Option<String>,
    pub assigned_role_id: Option<String>,
    pub assigned_role_name: Option<String>,
    pub due_on: Option<SqlDate>,
    pub snoozed_until: Option<SqlDate>,
    pub created_by: String,
    pub created_by_name: String,
    pub created_at: String,
    pub completed_by: Option<String>,
    pub completed_by_name: Option<String>,
    pub completed_at: Option<String>,
    pub completion_note: Option<String>,
    pub allowed_actions: Vec<TaskAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffTaskEventView {
    pub id: String,
    pub position: i64,
    pub event_type: String,
    pub occurred_at: String,
    pub user_id: String,
    pub user_name: String,
    pub assigned_user_id: Option<String>,
    pub assigned_user_name: Option<String>,
    pub assigned_role_id: Option<String>,
    pub assigned_role_name: Option<String>,
    pub snoozed_until: Option<SqlDate>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffTaskDetail {
    pub task: StaffTaskView,
    pub events: Vec<StaffTaskEventView>,
}

#[derive(Debug)]
pub enum TaskError {
    UnknownOffice,
    UnknownPatient,
    PatientNotActive,
    UnknownTask,
    UnknownUser,
    UnknownRole,
    UnknownEntity,
    TitleRequired,
    ReasonRequired,
    EntityPairingInvalid,
    AssigneeConflict,
    SnoozeDateMustBeFuture,
    Lifecycle(TaskRefusal),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for TaskError {
    fn from(failure: rusqlite::Error) -> Self {
        TaskError::Database(failure)
    }
}

impl From<ZoneError> for TaskError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(database) => TaskError::Database(database),
            ZoneError::UnknownOffice => TaskError::UnknownOffice,
            other => TaskError::Zone(other),
        }
    }
}

impl From<TaskRefusal> for TaskError {
    fn from(refusal: TaskRefusal) -> Self {
        TaskError::Lifecycle(refusal)
    }
}

impl From<TaskError> for CommandError {
    fn from(failure: TaskError) -> Self {
        match failure {
            TaskError::Database(database) => CommandError::Database(database),
            TaskError::Zone(zone) => CommandError::Zone(zone),
            other => CommandError::Task(other),
        }
    }
}

struct StoredTask {
    id: String,
    office_id: String,
    patient_id: Option<String>,
    entity_kind: String,
    entity_id: Option<String>,
    priority: String,
    status: TaskState,
}

pub fn create_staff_task(
    db: &Db,
    request: &CommandRequest,
    input: &NewStaffTask,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = vec![input.office_id.to_string()];
    let mut accesses = commands::accesses_at(Permission::PatientEdit, &offices);
    if input.patient_id.is_some() || input.entity_kind != TaskEntityKind::None {
        accesses.extend(commands::accesses_at(Permission::PatientView, &offices));
    }
    let task_id = commands::run_refusable_all(
        db,
        CREATE_STAFF_TASK,
        request,
        &accesses,
        None,
        |db, command| create_task_tx(db, request, input, command),
    )?;
    load_task_detail(db, &task_id).map_err(CommandError::from)
}

pub fn assign_staff_task(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    assignment: &TaskAssignment,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let updated_id = commands::run_refusable_at_offices(
        db,
        ASSIGN_STAFF_TASK,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| assign_task_tx(db, request, task_id, assignment, command),
    )?;
    load_task_detail(db, &updated_id).map_err(CommandError::from)
}

pub fn snooze_staff_task(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    snoozed_until: SqlDate,
    note: Option<&str>,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let updated_id = commands::run_refusable_at_offices(
        db,
        SNOOZE_STAFF_TASK,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| snooze_task_tx(db, request, task_id, snoozed_until, note, command),
    )?;
    load_task_detail(db, &updated_id).map_err(CommandError::from)
}

pub fn reopen_staff_task(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    note: Option<&str>,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let updated_id = commands::run_refusable_at_offices(
        db,
        REOPEN_STAFF_TASK,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| reopen_task_tx(db, request, task_id, note, command),
    )?;
    load_task_detail(db, &updated_id).map_err(CommandError::from)
}

pub fn complete_staff_task(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    completion_note: Option<&str>,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let updated_id = commands::run_refusable_at_offices(
        db,
        COMPLETE_STAFF_TASK,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| complete_task_tx(db, request, task_id, completion_note, command),
    )?;
    load_task_detail(db, &updated_id).map_err(CommandError::from)
}

pub fn cancel_staff_task(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    reason: &str,
) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let updated_id = commands::run_refusable_at_offices(
        db,
        CANCEL_STAFF_TASK,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| cancel_task_tx(db, request, task_id, reason, command),
    )?;
    load_task_detail(db, &updated_id).map_err(CommandError::from)
}

pub fn get_task(db: &Db, reader: &Reader, task_id: &str) -> Result<StaffTaskDetail, CommandError> {
    let offices = task_scope_offices(db, task_id)?;
    let target = ReadTarget::Scope {
        table: STAFF_TASK_TABLE,
        id: task_id,
    };
    for access in commands::accesses_at(Permission::PatientView, &offices) {
        commands::authorize_read(db, reader, GET_TASK, access, target)?;
    }
    commands::read_at_offices(
        db,
        reader,
        GET_TASK,
        Permission::ScheduleView,
        &offices,
        target,
        |db| load_task_detail(db, task_id),
    )
}

pub fn list_patient_tasks(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    status: Option<TaskState>,
) -> Result<Vec<StaffTaskView>, CommandError> {
    let offices = patient_scope_offices(db, patient_id)?;
    let target = ReadTarget::Scope {
        table: PATIENT_TABLE,
        id: patient_id,
    };
    for access in commands::accesses_at(Permission::PatientView, &offices) {
        commands::authorize_read(db, reader, LIST_PATIENT_TASKS, access, target)?;
    }
    commands::read_at_offices(
        db,
        reader,
        LIST_PATIENT_TASKS,
        Permission::ScheduleView,
        &offices,
        target,
        |db| -> Result<Vec<StaffTaskView>, TaskError> {
            require_patient_exists(db, patient_id)?;
            let schedule_offices =
                permissions::offices_permitting(db, reader.user_id, Permission::ScheduleView)?;
            let patient_offices =
                permissions::offices_permitting(db, reader.user_id, Permission::PatientView)?;
            let held_both: BTreeSet<String> = schedule_offices
                .intersection(&patient_offices)
                .cloned()
                .collect();
            let rows = load_patient_task_rows(db, patient_id, &held_both, status)?;
            Ok(rows)
        },
    )
}

pub fn list_tasks(
    db: &Db,
    reader: &Reader,
    filter: &TaskFilter,
) -> Result<Vec<StaffTaskView>, CommandError> {
    if let Some(patient_id) = filter.patient_id {
        let offices = match filter.office_id {
            Some(office_id) => vec![office_id.to_string()],
            None => patient_scope_offices(db, patient_id)?,
        };
        let target = ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        };
        for access in commands::accesses_at(Permission::PatientView, &offices) {
            commands::authorize_read(db, reader, LIST_TASKS, access, target)?;
        }
        return commands::read_at_offices(
            db,
            reader,
            LIST_TASKS,
            Permission::ScheduleView,
            &offices,
            target,
            |db| list_tasks_inner(db, reader, filter),
        );
    }
    let access = Access {
        permission: Permission::ScheduleView,
        office_id: filter.office_id,
    };
    let target = match filter.office_id {
        Some(office_id) => ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        None => ReadTarget::Query,
    };
    commands::read(db, reader, LIST_TASKS, access, target, |db| {
        list_tasks_inner(db, reader, filter)
    })
}

fn list_tasks_inner(
    db: &Db,
    reader: &Reader,
    filter: &TaskFilter,
) -> Result<Vec<StaffTaskView>, TaskError> {
    if let Some(office_id) = filter.office_id {
        require_office_practice(db, office_id)?;
    }
    if let Some(patient_id) = filter.patient_id {
        require_patient_exists(db, patient_id)?;
    }
    let schedule_offices =
        permissions::offices_permitting(db, reader.user_id, Permission::ScheduleView)?;
    let patient_offices =
        permissions::offices_permitting(db, reader.user_id, Permission::PatientView)?;
    let matched_patients: Option<BTreeSet<String>> = match filter.patient_id {
        Some(patient_id) => Some(patient_ids_with_merged(db, patient_id)?),
        None => None,
    };
    let all_rows = load_all_task_views(db)?;
    let mut out = Vec::new();
    for task in all_rows {
        if !schedule_offices.contains(&task.office_id) {
            continue;
        }
        if task.patient_id.is_some() && !patient_offices.contains(&task.office_id) {
            continue;
        }
        if let Some(wanted_office) = filter.office_id
            && task.office_id != wanted_office
        {
            continue;
        }
        if let Some(wanted_patients) = matched_patients.as_ref()
            && !task
                .patient_id
                .as_deref()
                .is_some_and(|pid| wanted_patients.contains(pid))
        {
            continue;
        }
        if filter.mine && task.assigned_user_id.as_deref() != Some(reader.user_id) {
            continue;
        }
        if filter.unassigned && (task.assigned_user_id.is_some() || task.assigned_role_id.is_some())
        {
            continue;
        }
        if let Some(role_id) = filter.role_id
            && task.assigned_role_id.as_deref() != Some(role_id)
        {
            continue;
        }
        if !matches_status_filter(&task, filter.status) {
            continue;
        }
        if filter.overdue_only && !task.overdue {
            continue;
        }
        if let Some(cutoff) = filter.due_on_or_before
            && !task.due_on.is_some_and(|due| due.0 <= cutoff.0)
        {
            continue;
        }
        out.push(task);
    }
    sort_active_tasks(&mut out);
    if filter.patient_id.is_none() {
        for task in &out {
            if let Some(patient_id) = task.patient_id.as_deref() {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    LIST_TASKS,
                    STAFF_TASK_TABLE,
                    &task.id,
                    patient_id,
                )?;
            }
        }
    }
    Ok(out)
}

fn matches_status_filter(task: &StaffTaskView, status: Option<TaskState>) -> bool {
    match status {
        None | Some(TaskState::Open) => task.actionable,
        Some(TaskState::Snoozed) => task.status == TaskState::Snoozed,
        Some(TaskState::Completed) => task.status == TaskState::Completed,
        Some(TaskState::Cancelled) => task.status == TaskState::Cancelled,
    }
}

pub(crate) fn create_task_tx(
    db: &Db,
    request: &CommandRequest,
    input: &NewStaffTask,
    command: &Command,
) -> Result<String, TaskError> {
    let title = require_nonblank(input.title, TaskError::TitleRequired)?;
    let notes = optional_trimmed(input.notes);
    let entity_id = optional_trimmed(input.entity_id);
    validate_entity_pairing(input.entity_kind, entity_id, input.patient_id)?;
    validate_assignee(db, input.assigned_user_id, input.assigned_role_id)?;
    let practice_id = require_office_practice(db, input.office_id)?;
    let resolved_patient_id =
        resolve_entity_and_patient(db, input.entity_kind, entity_id, input.patient_id)?;

    let task_id = new_ulid(db)?;
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO staff_task ( \
            id, practice_id, office_id, patient_id, entity_kind, entity_id, title, notes, \
            priority, status, assigned_user_id, assigned_role_id, due_on, snoozed_until, \
            created_by, created_at, completed_by, completed_at, completion_note, command_id \
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, NULL, ?14, ?15, NULL, NULL, NULL, ?16)",
        params![
            task_id,
            practice_id,
            input.office_id,
            resolved_patient_id.as_deref(),
            input.entity_kind.as_str(),
            entity_id,
            title,
            notes,
            input.priority.as_str(),
            TaskState::Open.as_str(),
            input.assigned_user_id,
            input.assigned_role_id,
            input.due_on,
            request.user_id,
            now,
            command.id(),
        ],
    )?;
    append_event(
        db,
        &task_id,
        CREATED_EVENT_TYPE,
        &now,
        request.user_id,
        input.assigned_user_id,
        input.assigned_role_id,
        None,
        notes,
        command.id(),
    )?;
    commands::audit_success(
        db,
        request,
        CREATE_STAFF_TASK,
        STAFF_TASK_TABLE,
        &task_id,
        resolved_patient_id.as_deref(),
        command.id(),
    )?;
    crate::domain_events::append_domain_event(
        db,
        command.id(),
        &crate::domain_events::NewDomainEvent {
            event_type: crate::domain_events::DomainEventType::TaskCreated,
            entity_kind: STAFF_TASK_TABLE,
            entity_id: &task_id,
            office_id: Some(input.office_id),
            patient_id: resolved_patient_id.as_deref(),
            payload_json: serde_json::json!({
                "linked_entity_kind": input.entity_kind.as_str(),
                "linked_entity_id": entity_id,
                "priority": input.priority.as_str(),
                "due_on": input.due_on.map(|date| date.0.to_string()),
                "assigned_user_id": input.assigned_user_id,
                "assigned_role_id": input.assigned_role_id,
            })
            .to_string(),
        },
    )?;
    Ok(task_id)
}

fn assign_task_tx(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    assignment: &TaskAssignment,
    command: &Command,
) -> Result<String, TaskError> {
    let stored = load_stored_task(db, task_id)?.ok_or(TaskError::UnknownTask)?;
    let next_state = transition(stored.status, TaskEvent::Assign)?;
    validate_assignee(db, assignment.assigned_user_id, assignment.assigned_role_id)?;
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE staff_task \
         SET status = ?1, assigned_user_id = ?2, assigned_role_id = ?3, command_id = ?4 \
         WHERE id = ?5",
        params![
            next_state.as_str(),
            assignment.assigned_user_id,
            assignment.assigned_role_id,
            command.id(),
            stored.id,
        ],
    )?;
    append_event(
        db,
        &stored.id,
        TaskEvent::Assign.event_type_str(),
        &now,
        request.user_id,
        assignment.assigned_user_id,
        assignment.assigned_role_id,
        None,
        None,
        command.id(),
    )?;
    commands::audit_success(
        db,
        request,
        ASSIGN_STAFF_TASK,
        STAFF_TASK_TABLE,
        &stored.id,
        stored.patient_id.as_deref(),
        command.id(),
    )?;
    Ok(stored.id)
}

fn snooze_task_tx(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    snoozed_until: SqlDate,
    note: Option<&str>,
    command: &Command,
) -> Result<String, TaskError> {
    let stored = load_stored_task(db, task_id)?.ok_or(TaskError::UnknownTask)?;
    let next_state = transition(stored.status, TaskEvent::Snooze)?;
    let building_today = local_time::local_today(db, &stored.office_id)?;
    if snoozed_until.0 <= building_today {
        return Err(TaskError::SnoozeDateMustBeFuture);
    }
    let trimmed_note = optional_trimmed(note);
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE staff_task \
         SET status = ?1, snoozed_until = ?2, command_id = ?3 \
         WHERE id = ?4",
        params![next_state.as_str(), snoozed_until, command.id(), stored.id],
    )?;
    append_event(
        db,
        &stored.id,
        TaskEvent::Snooze.event_type_str(),
        &now,
        request.user_id,
        None,
        None,
        Some(snoozed_until),
        trimmed_note,
        command.id(),
    )?;
    commands::audit_success(
        db,
        request,
        SNOOZE_STAFF_TASK,
        STAFF_TASK_TABLE,
        &stored.id,
        stored.patient_id.as_deref(),
        command.id(),
    )?;
    Ok(stored.id)
}

fn reopen_task_tx(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    note: Option<&str>,
    command: &Command,
) -> Result<String, TaskError> {
    let stored = load_stored_task(db, task_id)?.ok_or(TaskError::UnknownTask)?;
    let next_state = transition(stored.status, TaskEvent::Reopen)?;
    let trimmed_note = optional_trimmed(note);
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE staff_task \
         SET status = ?1, snoozed_until = NULL, completed_by = NULL, completed_at = NULL, \
             completion_note = NULL, command_id = ?2 \
         WHERE id = ?3",
        params![next_state.as_str(), command.id(), stored.id],
    )?;
    append_event(
        db,
        &stored.id,
        TaskEvent::Reopen.event_type_str(),
        &now,
        request.user_id,
        None,
        None,
        None,
        trimmed_note,
        command.id(),
    )?;
    commands::audit_success(
        db,
        request,
        REOPEN_STAFF_TASK,
        STAFF_TASK_TABLE,
        &stored.id,
        stored.patient_id.as_deref(),
        command.id(),
    )?;
    Ok(stored.id)
}

fn complete_task_tx(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    completion_note: Option<&str>,
    command: &Command,
) -> Result<String, TaskError> {
    let stored = load_stored_task(db, task_id)?.ok_or(TaskError::UnknownTask)?;
    let next_state = transition(stored.status, TaskEvent::Complete)?;
    let trimmed_note = optional_trimmed(completion_note);
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE staff_task \
         SET status = ?1, snoozed_until = NULL, completed_by = ?2, completed_at = ?3, \
             completion_note = ?4, command_id = ?5 \
         WHERE id = ?6",
        params![
            next_state.as_str(),
            request.user_id,
            now,
            trimmed_note,
            command.id(),
            stored.id,
        ],
    )?;
    append_event(
        db,
        &stored.id,
        TaskEvent::Complete.event_type_str(),
        &now,
        request.user_id,
        None,
        None,
        None,
        trimmed_note,
        command.id(),
    )?;
    commands::audit_success(
        db,
        request,
        COMPLETE_STAFF_TASK,
        STAFF_TASK_TABLE,
        &stored.id,
        stored.patient_id.as_deref(),
        command.id(),
    )?;
    crate::domain_events::append_domain_event(
        db,
        command.id(),
        &crate::domain_events::NewDomainEvent {
            event_type: crate::domain_events::DomainEventType::TaskCompleted,
            entity_kind: STAFF_TASK_TABLE,
            entity_id: &stored.id,
            office_id: Some(&stored.office_id),
            patient_id: stored.patient_id.as_deref(),
            payload_json: serde_json::json!({
                "linked_entity_kind": stored.entity_kind,
                "linked_entity_id": stored.entity_id,
                "priority": stored.priority,
            })
            .to_string(),
        },
    )?;
    Ok(stored.id)
}

fn cancel_task_tx(
    db: &Db,
    request: &CommandRequest,
    task_id: &str,
    reason: &str,
    command: &Command,
) -> Result<String, TaskError> {
    let stored = load_stored_task(db, task_id)?.ok_or(TaskError::UnknownTask)?;
    let next_state = transition(stored.status, TaskEvent::Cancel)?;
    let trimmed_reason = require_nonblank(reason, TaskError::ReasonRequired)?;
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE staff_task \
         SET status = ?1, snoozed_until = NULL, completed_by = NULL, completed_at = NULL, \
             completion_note = NULL, command_id = ?2 \
         WHERE id = ?3",
        params![next_state.as_str(), command.id(), stored.id],
    )?;
    append_event(
        db,
        &stored.id,
        TaskEvent::Cancel.event_type_str(),
        &now,
        request.user_id,
        None,
        None,
        None,
        Some(trimmed_reason),
        command.id(),
    )?;
    commands::audit_success_with_reason(
        db,
        request,
        CANCEL_STAFF_TASK,
        STAFF_TASK_TABLE,
        &stored.id,
        stored.patient_id.as_deref(),
        command.id(),
        Some(trimmed_reason),
    )?;
    Ok(stored.id)
}

#[allow(clippy::too_many_arguments)]
fn append_event(
    db: &Db,
    task_id: &str,
    event_type: &str,
    occurred_at: &str,
    user_id: &str,
    assigned_user_id: Option<&str>,
    assigned_role_id: Option<&str>,
    snoozed_until: Option<SqlDate>,
    note: Option<&str>,
    command_id: &str,
) -> Result<(), TaskError> {
    let event_id = new_ulid(db)?;
    let position: i64 = db.conn().query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM staff_task_event",
        [],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "INSERT INTO staff_task_event ( \
            id, position, task_id, event_type, occurred_at, user_id, \
            assigned_user_id, assigned_role_id, snoozed_until, note, command_id \
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            event_id,
            position,
            task_id,
            event_type,
            occurred_at,
            user_id,
            assigned_user_id,
            assigned_role_id,
            snoozed_until,
            note,
            command_id,
        ],
    )?;
    Ok(())
}

fn require_nonblank(text: &str, error: TaskError) -> Result<&str, TaskError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Err(error)
    } else {
        Ok(trimmed)
    }
}

fn optional_trimmed(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|value| !value.is_empty())
}

fn validate_entity_pairing(
    entity_kind: TaskEntityKind,
    entity_id: Option<&str>,
    patient_id: Option<&str>,
) -> Result<(), TaskError> {
    if (entity_kind == TaskEntityKind::None) != entity_id.is_none() {
        return Err(TaskError::EntityPairingInvalid);
    }
    if entity_kind == TaskEntityKind::Patient && patient_id != entity_id {
        return Err(TaskError::EntityPairingInvalid);
    }
    Ok(())
}

fn validate_assignee(
    db: &Db,
    assigned_user_id: Option<&str>,
    assigned_role_id: Option<&str>,
) -> Result<(), TaskError> {
    if assigned_user_id.is_some() && assigned_role_id.is_some() {
        return Err(TaskError::AssigneeConflict);
    }
    if let Some(user_id) = assigned_user_id {
        let found: Option<String> = db
            .conn()
            .query_row("SELECT id FROM user WHERE id = ?1", [user_id], |row| {
                row.get(0)
            })
            .optional()?;
        if found.is_none() {
            return Err(TaskError::UnknownUser);
        }
    }
    if let Some(role_id) = assigned_role_id {
        let found: Option<String> = db
            .conn()
            .query_row("SELECT id FROM role WHERE id = ?1", [role_id], |row| {
                row.get(0)
            })
            .optional()?;
        if found.is_none() {
            return Err(TaskError::UnknownRole);
        }
    }
    Ok(())
}

fn require_office_practice(db: &Db, office_id: &str) -> Result<String, TaskError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(TaskError::UnknownOffice)
}

fn require_patient_exists(db: &Db, patient_id: &str) -> Result<(), TaskError> {
    let found: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(TaskError::UnknownPatient);
    }
    Ok(())
}

fn require_active_patient(db: &Db, patient_id: &str) -> Result<(), TaskError> {
    let state: Option<String> = db
        .conn()
        .query_row(
            "SELECT record_state FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?;
    match state.as_deref() {
        None => Err(TaskError::UnknownPatient),
        Some(value) if value == ACTIVE_RECORD_STATE => Ok(()),
        Some(_) => Err(TaskError::PatientNotActive),
    }
}

fn resolve_entity_and_patient(
    db: &Db,
    entity_kind: TaskEntityKind,
    entity_id: Option<&str>,
    patient_id: Option<&str>,
) -> Result<Option<String>, TaskError> {
    if let Some(pid) = patient_id {
        require_active_patient(db, pid)?;
    }
    let Some(eid) = entity_id else {
        return Ok(patient_id.map(str::to_string));
    };
    match entity_kind {
        TaskEntityKind::None => Err(TaskError::EntityPairingInvalid),
        TaskEntityKind::Patient => Ok(Some(eid.to_string())),
        TaskEntityKind::Appointment => resolve_chart_entity(
            db,
            "SELECT c.patient_id FROM appointment a JOIN chart c ON c.id = a.chart_id WHERE a.id = ?1",
            eid,
            patient_id,
        ),
        TaskEntityKind::Claim => resolve_chart_entity(
            db,
            "SELECT c.patient_id FROM claim cl JOIN chart c ON c.id = cl.chart_id WHERE cl.id = ?1",
            eid,
            patient_id,
        ),
        TaskEntityKind::TreatmentPlan => {
            let Some(chart_id) = crate::chart_events::plan::chart_id(db, eid)? else {
                return Err(TaskError::UnknownEntity);
            };
            resolve_chart_entity(
                db,
                "SELECT patient_id FROM chart WHERE id = ?1",
                &chart_id,
                patient_id,
            )
        }
        TaskEntityKind::LabCase => resolve_chart_entity(
            db,
            "SELECT c.patient_id FROM lab_case lc JOIN chart c ON c.id = lc.chart_id WHERE lc.id = ?1",
            eid,
            patient_id,
        ),
        TaskEntityKind::WebSubmission => {
            let matched: Option<Option<String>> = db
                .conn()
                .query_row(
                    "SELECT matched_patient_id FROM web_submission WHERE id = ?1",
                    [eid],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(matched_patient) = matched else {
                return Err(TaskError::UnknownEntity);
            };
            match (patient_id, matched_patient) {
                (Some(given), Some(found)) if given != found => {
                    Err(TaskError::EntityPairingInvalid)
                }
                (Some(given), _) => Ok(Some(given.to_string())),
                (None, Some(found)) => Ok(Some(found)),
                (None, None) => Ok(None),
            }
        }
    }
}

fn resolve_chart_entity(
    db: &Db,
    sql: &str,
    entity_id: &str,
    patient_id: Option<&str>,
) -> Result<Option<String>, TaskError> {
    let found: Option<String> = db
        .conn()
        .query_row(sql, [entity_id], |row| row.get(0))
        .optional()?;
    let Some(entity_patient_id) = found else {
        return Err(TaskError::UnknownEntity);
    };
    if let Some(given) = patient_id
        && given != entity_patient_id
    {
        return Err(TaskError::EntityPairingInvalid);
    }
    Ok(Some(entity_patient_id))
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    stmt.query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()
}

fn task_scope_offices(db: &Db, task_id: &str) -> rusqlite::Result<Vec<String>> {
    match db
        .conn()
        .query_row(
            "SELECT office_id FROM staff_task WHERE id = ?1",
            [task_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        Some(office_id) => Ok(vec![office_id]),
        None => all_office_ids(db),
    }
}

fn patient_scope_offices(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<String>> {
    match db
        .conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        Some(office_id) => Ok(vec![office_id]),
        None => all_office_ids(db),
    }
}

fn patient_ids_with_merged(db: &Db, patient_id: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = db.conn().prepare(&format!(
        "SELECT id FROM patient WHERE {}",
        patient_merge::merged_patient_ids_expr("id")
    ))?;
    stmt.query_map([patient_id], |row| row.get(0))?
        .collect::<rusqlite::Result<BTreeSet<String>>>()
}

fn load_stored_task(db: &Db, task_id: &str) -> Result<Option<StoredTask>, TaskError> {
    let row = db
        .conn()
        .query_row(
            "SELECT id, office_id, patient_id, entity_kind, entity_id, priority, status \
             FROM staff_task WHERE id = ?1",
            [task_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    match row {
        None => Ok(None),
        Some((id, office_id, patient_id, entity_kind, entity_id, priority, status_text)) => {
            let status = TaskState::parse(&status_text).ok_or_else(|| {
                TaskError::Database(rusqlite::Error::InvalidColumnType(
                    6,
                    "status".to_string(),
                    rusqlite::types::Type::Text,
                ))
            })?;
            Ok(Some(StoredTask {
                id,
                office_id,
                patient_id,
                entity_kind,
                entity_id,
                priority,
                status,
            }))
        }
    }
}

struct RawTaskRow {
    id: String,
    practice_id: String,
    office_id: String,
    patient_id: Option<String>,
    patient_first: Option<String>,
    patient_last: Option<String>,
    entity_kind: String,
    entity_id: Option<String>,
    title: String,
    notes: Option<String>,
    priority: String,
    status: String,
    assigned_user_id: Option<String>,
    assigned_user_name: Option<String>,
    assigned_role_id: Option<String>,
    assigned_role_name: Option<String>,
    due_on: Option<SqlDate>,
    snoozed_until: Option<SqlDate>,
    created_by: String,
    created_by_name: String,
    created_at: String,
    completed_by: Option<String>,
    completed_by_name: Option<String>,
    completed_at: Option<String>,
    completion_note: Option<String>,
}

const TASK_SELECT: &str = "SELECT \
    t.id, t.practice_id, t.office_id, t.patient_id, per.first_name, per.last_name, \
    t.entity_kind, t.entity_id, t.title, t.notes, t.priority, t.status, \
    t.assigned_user_id, au.name, t.assigned_role_id, ar.name, \
    t.due_on, t.snoozed_until, \
    t.created_by, cu.name, t.created_at, \
    t.completed_by, du.name, t.completed_at, t.completion_note \
FROM staff_task t \
LEFT JOIN patient pat ON pat.id = t.patient_id \
LEFT JOIN person per ON per.id = pat.person_id \
LEFT JOIN user au ON au.id = t.assigned_user_id \
LEFT JOIN role ar ON ar.id = t.assigned_role_id \
JOIN user cu ON cu.id = t.created_by \
LEFT JOIN user du ON du.id = t.completed_by";

fn map_raw_task_row(row: &rusqlite::Row) -> rusqlite::Result<RawTaskRow> {
    Ok(RawTaskRow {
        id: row.get(0)?,
        practice_id: row.get(1)?,
        office_id: row.get(2)?,
        patient_id: row.get(3)?,
        patient_first: row.get(4)?,
        patient_last: row.get(5)?,
        entity_kind: row.get(6)?,
        entity_id: row.get(7)?,
        title: row.get(8)?,
        notes: row.get(9)?,
        priority: row.get(10)?,
        status: row.get(11)?,
        assigned_user_id: row.get(12)?,
        assigned_user_name: row.get(13)?,
        assigned_role_id: row.get(14)?,
        assigned_role_name: row.get(15)?,
        due_on: row.get(16)?,
        snoozed_until: row.get(17)?,
        created_by: row.get(18)?,
        created_by_name: row.get(19)?,
        created_at: row.get(20)?,
        completed_by: row.get(21)?,
        completed_by_name: row.get(22)?,
        completed_at: row.get(23)?,
        completion_note: row.get(24)?,
    })
}

fn hydrate_task_view(
    raw: RawTaskRow,
    office_days: &BTreeMap<String, NaiveDate>,
) -> Result<StaffTaskView, TaskError> {
    let entity_kind = TaskEntityKind::parse(&raw.entity_kind).ok_or_else(|| {
        TaskError::Database(rusqlite::Error::InvalidColumnType(
            6,
            "entity_kind".to_string(),
            rusqlite::types::Type::Text,
        ))
    })?;
    let priority = TaskPriority::parse(&raw.priority).ok_or_else(|| {
        TaskError::Database(rusqlite::Error::InvalidColumnType(
            10,
            "priority".to_string(),
            rusqlite::types::Type::Text,
        ))
    })?;
    let status = TaskState::parse(&raw.status).ok_or_else(|| {
        TaskError::Database(rusqlite::Error::InvalidColumnType(
            11,
            "status".to_string(),
            rusqlite::types::Type::Text,
        ))
    })?;
    let building_day = office_days[&raw.office_id];
    let actionable = is_actionable(status, raw.snoozed_until, building_day);
    let overdue = actionable && raw.due_on.is_some_and(|due| due.0 < building_day);
    let patient_name = match (raw.patient_first.as_deref(), raw.patient_last.as_deref()) {
        (Some(first), Some(last)) => Some(display_name(first, last)),
        _ => None,
    };
    Ok(StaffTaskView {
        id: raw.id,
        practice_id: raw.practice_id,
        office_id: raw.office_id,
        patient_id: raw.patient_id,
        patient_name,
        entity_kind,
        entity_id: raw.entity_id,
        title: raw.title,
        notes: raw.notes,
        priority,
        status,
        actionable,
        overdue,
        assigned_user_id: raw.assigned_user_id,
        assigned_user_name: raw.assigned_user_name,
        assigned_role_id: raw.assigned_role_id,
        assigned_role_name: raw.assigned_role_name,
        due_on: raw.due_on,
        snoozed_until: raw.snoozed_until,
        created_by: raw.created_by,
        created_by_name: raw.created_by_name,
        created_at: raw.created_at,
        completed_by: raw.completed_by,
        completed_by_name: raw.completed_by_name,
        completed_at: raw.completed_at,
        completion_note: raw.completion_note,
        allowed_actions: allowed_actions(status),
    })
}

pub(crate) fn is_actionable(
    status: TaskState,
    snoozed_until: Option<SqlDate>,
    building_day: NaiveDate,
) -> bool {
    match status {
        TaskState::Open => true,
        TaskState::Snoozed => snoozed_until.is_some_and(|until| until.0 <= building_day),
        TaskState::Completed | TaskState::Cancelled => false,
    }
}

fn load_office_days(
    db: &Db,
    office_ids: &BTreeSet<String>,
) -> Result<BTreeMap<String, NaiveDate>, TaskError> {
    office_ids
        .iter()
        .map(|office_id| {
            let today = local_time::local_today(db, office_id)?;
            Ok((office_id.clone(), today))
        })
        .collect()
}

fn load_all_task_views(db: &Db) -> Result<Vec<StaffTaskView>, TaskError> {
    let mut stmt = db.conn().prepare(TASK_SELECT)?;
    let raw_rows: Vec<RawTaskRow> = stmt
        .query_map([], map_raw_task_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let office_ids: BTreeSet<String> = raw_rows.iter().map(|row| row.office_id.clone()).collect();
    let office_days = load_office_days(db, &office_ids)?;
    raw_rows
        .into_iter()
        .map(|raw| hydrate_task_view(raw, &office_days))
        .collect()
}

fn load_patient_task_rows(
    db: &Db,
    patient_id: &str,
    held_offices: &BTreeSet<String>,
    status: Option<TaskState>,
) -> Result<Vec<StaffTaskView>, TaskError> {
    let sql = format!(
        "{TASK_SELECT} WHERE {}",
        patient_merge::merged_patient_ids_expr("t.patient_id")
    );
    let mut stmt = db.conn().prepare(&sql)?;
    let raw_rows: Vec<RawTaskRow> = stmt
        .query_map([patient_id], map_raw_task_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let office_ids: BTreeSet<String> = raw_rows.iter().map(|row| row.office_id.clone()).collect();
    let office_days = load_office_days(db, &office_ids)?;
    let mut out = Vec::new();
    for raw in raw_rows {
        if !held_offices.contains(&raw.office_id) {
            continue;
        }
        let view = hydrate_task_view(raw, &office_days)?;
        if let Some(wanted) = status
            && !matches_status_filter(&view, Some(wanted))
        {
            continue;
        }
        out.push(view);
    }
    out.sort_by(|left, right| {
        let left_group = if left.actionable {
            0
        } else if left.status == TaskState::Snoozed {
            1
        } else {
            2
        };
        let right_group = if right.actionable {
            0
        } else if right.status == TaskState::Snoozed {
            1
        } else {
            2
        };
        left_group
            .cmp(&right_group)
            .then_with(|| priority_rank(left.priority).cmp(&priority_rank(right.priority)))
            .then_with(|| due_sort_key(left.due_on).cmp(&due_sort_key(right.due_on)))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(out)
}

fn load_task_detail(db: &Db, task_id: &str) -> Result<StaffTaskDetail, TaskError> {
    let sql = format!("{TASK_SELECT} WHERE t.id = ?1");
    let raw = db
        .conn()
        .query_row(&sql, [task_id], map_raw_task_row)
        .optional()?
        .ok_or(TaskError::UnknownTask)?;
    let office_ids: BTreeSet<String> = [raw.office_id.clone()].into_iter().collect();
    let office_days = load_office_days(db, &office_ids)?;
    let task = hydrate_task_view(raw, &office_days)?;
    let events = load_task_events(db, task_id)?;
    Ok(StaffTaskDetail { task, events })
}

fn load_task_events(db: &Db, task_id: &str) -> Result<Vec<StaffTaskEventView>, TaskError> {
    let mut stmt = db.conn().prepare(
        "SELECT \
            e.id, e.position, e.event_type, e.occurred_at, e.user_id, u.name, \
            e.assigned_user_id, au.name, e.assigned_role_id, ar.name, \
            e.snoozed_until, e.note \
         FROM staff_task_event e \
         JOIN user u ON u.id = e.user_id \
         LEFT JOIN user au ON au.id = e.assigned_user_id \
         LEFT JOIN role ar ON ar.id = e.assigned_role_id \
         WHERE e.task_id = ?1 \
         ORDER BY e.position ASC",
    )?;
    let events = stmt
        .query_map([task_id], |row| {
            Ok(StaffTaskEventView {
                id: row.get(0)?,
                position: row.get(1)?,
                event_type: row.get(2)?,
                occurred_at: row.get(3)?,
                user_id: row.get(4)?,
                user_name: row.get(5)?,
                assigned_user_id: row.get(6)?,
                assigned_user_name: row.get(7)?,
                assigned_role_id: row.get(8)?,
                assigned_role_name: row.get(9)?,
                snoozed_until: row.get(10)?,
                note: row.get(11)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(events)
}

pub(crate) fn priority_rank(priority: TaskPriority) -> u8 {
    match priority {
        TaskPriority::Urgent => 0,
        TaskPriority::Important => 1,
        TaskPriority::Fyi => 2,
    }
}

fn due_sort_key(due_on: Option<SqlDate>) -> (u8, String) {
    match due_on {
        Some(day) => (0, date_text(day.0)),
        None => (1, String::new()),
    }
}

fn sort_active_tasks(tasks: &mut [StaffTaskView]) {
    tasks.sort_by(|left, right| {
        priority_rank(left.priority)
            .cmp(&priority_rank(right.priority))
            .then_with(|| due_sort_key(left.due_on).cmp(&due_sort_key(right.due_on)))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });
}
