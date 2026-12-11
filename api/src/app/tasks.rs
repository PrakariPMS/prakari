use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::dates::{SqlDate, parse_date};
use prakari::tasks::{
    self, NewStaffTask, TaskAssignment, TaskEntityKind, TaskError, TaskFilter, TaskPriority,
    TaskRefusal,
};
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, ForbiddenMapping, IdempotencyMapping, Params,
    StrictJson, map_command_error_with, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{
    AssignStaffTaskRequest, CancelStaffTaskRequest, CompleteStaffTaskRequest,
    CreateStaffTaskRequest, ReopenStaffTaskRequest, SnoozeStaffTaskRequest, StaffTaskDetailPayload,
    StaffTaskPayload, TaskStatePayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/tasks", get(read_tasks).post(post_create_staff_task))
        .route("/tasks/{task_id}", get(read_task))
        .route("/tasks/{task_id}/assign", post(post_assign_staff_task))
        .route("/tasks/{task_id}/snooze", post(post_snooze_staff_task))
        .route("/tasks/{task_id}/reopen", post(post_reopen_staff_task))
        .route("/tasks/{task_id}/complete", post(post_complete_staff_task))
        .route("/tasks/{task_id}/cancel", post(post_cancel_staff_task))
        .query_route("/patients/{patient_id}/tasks", get(read_patient_tasks))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TasksQuery {
    #[serde(default)]
    mine: Option<bool>,
    #[serde(default)]
    unassigned: Option<bool>,
    #[serde(default)]
    role_id: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    status: Option<TaskStatePayload>,
    #[serde(default)]
    overdue_only: Option<bool>,
    #[serde(default)]
    due_on_or_before: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PatientTasksQuery {
    #[serde(default)]
    status: Option<TaskStatePayload>,
}

async fn read_tasks(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<TasksQuery>,
) -> Result<Json<Vec<StaffTaskPayload>>, ApiError> {
    if query
        .office_id
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
        || query
            .patient_id
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        || query
            .role_id
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
    {
        return Err(ApiError::InvalidQuery);
    }
    let due_on_or_before = match query.due_on_or_before.as_deref() {
        Some(text) => Some(SqlDate(parse_date(text).ok_or(ApiError::InvalidDate)?)),
        None => None,
    };
    let rows = app
        .run_read(caller, move |db, reader| {
            let filter = TaskFilter {
                mine: query.mine.unwrap_or(false),
                unassigned: query.unassigned.unwrap_or(false),
                role_id: query.role_id.as_deref(),
                office_id: query.office_id.as_deref(),
                patient_id: query.patient_id.as_deref(),
                status: query.status.map(Into::into),
                overdue_only: query.overdue_only.unwrap_or(false),
                due_on_or_before,
            };
            tasks::list_tasks(db, reader, &filter)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(task_command_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn read_patient_tasks(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    Params(query): Params<PatientTasksQuery>,
) -> Result<Json<Vec<StaffTaskPayload>>, ApiError> {
    let rows = app
        .run_read(caller, move |db, reader| {
            tasks::list_patient_tasks(db, reader, &patient_id, query.status.map(Into::into))
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(task_command_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn read_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    let detail = app
        .run_read(caller, move |db, reader| {
            tasks::get_task(db, reader, &task_id)
                .map(StaffTaskDetailPayload::from)
                .map_err(task_command_failure)
        })
        .await?;
    Ok(Json(detail))
}

async fn post_create_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<CreateStaffTaskRequest>,
) -> Result<(StatusCode, Json<StaffTaskDetailPayload>), ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let due_on = match body.due_on.as_deref() {
        Some(text) => Some(SqlDate(parse_date(text).ok_or(ApiError::InvalidDate)?)),
        None => None,
    };
    let (entity_kind, entity_id) = match (
        body.entity_kind,
        body.entity_id.as_deref(),
        body.patient_id.as_deref(),
    ) {
        (Some(kind), eid, _) => (kind.into(), eid.map(str::to_string)),
        (None, None, Some(pid)) => (TaskEntityKind::Patient, Some(pid.to_string())),
        (None, eid, _) => (TaskEntityKind::None, eid.map(str::to_string)),
    };
    let priority: TaskPriority = body
        .priority
        .map(Into::into)
        .unwrap_or(TaskPriority::Important);
    let key = body.idempotency_key.clone();
    let created = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let input = NewStaffTask {
                office_id: &body.office_id,
                patient_id: body.patient_id.as_deref(),
                entity_kind,
                entity_id: entity_id.as_deref(),
                title: &body.title,
                notes: body.notes.as_deref(),
                priority,
                assigned_user_id: body.assigned_user_id.as_deref(),
                assigned_role_id: body.assigned_role_id.as_deref(),
                due_on,
            };
            tasks::create_staff_task(db, request, &input)
                .map(StaffTaskDetailPayload::from)
                .map_err(task_command_failure)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn post_assign_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
    StrictJson(body): StrictJson<AssignStaffTaskRequest>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&task_id, &body)),
            move |db, request| {
                let assignment = TaskAssignment {
                    assigned_user_id: body.assigned_user_id.as_deref(),
                    assigned_role_id: body.assigned_role_id.as_deref(),
                };
                tasks::assign_staff_task(db, request, &task_id, &assignment)
                    .map(StaffTaskDetailPayload::from)
                    .map_err(task_command_failure)
            },
        )
        .await?;
    Ok(Json(updated))
}

async fn post_snooze_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
    StrictJson(body): StrictJson<SnoozeStaffTaskRequest>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let snoozed_until = SqlDate(parse_date(&body.snoozed_until).ok_or(ApiError::InvalidDate)?);
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&task_id, &body)),
            move |db, request| {
                tasks::snooze_staff_task(db, request, &task_id, snoozed_until, body.note.as_deref())
                    .map(StaffTaskDetailPayload::from)
                    .map_err(task_command_failure)
            },
        )
        .await?;
    Ok(Json(updated))
}

async fn post_reopen_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
    StrictJson(body): StrictJson<ReopenStaffTaskRequest>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&task_id, &body)),
            move |db, request| {
                tasks::reopen_staff_task(db, request, &task_id, body.note.as_deref())
                    .map(StaffTaskDetailPayload::from)
                    .map_err(task_command_failure)
            },
        )
        .await?;
    Ok(Json(updated))
}

async fn post_complete_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
    StrictJson(body): StrictJson<CompleteStaffTaskRequest>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&task_id, &body)),
            move |db, request| {
                tasks::complete_staff_task(db, request, &task_id, body.completion_note.as_deref())
                    .map(StaffTaskDetailPayload::from)
                    .map_err(task_command_failure)
            },
        )
        .await?;
    Ok(Json(updated))
}

async fn post_cancel_staff_task(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(task_id): Path<String>,
    StrictJson(body): StrictJson<CancelStaffTaskRequest>,
) -> Result<Json<StaffTaskDetailPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let updated = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&task_id, &body)),
            move |db, request| {
                tasks::cancel_staff_task(db, request, &task_id, &body.reason)
                    .map(StaffTaskDetailPayload::from)
                    .map_err(task_command_failure)
            },
        )
        .await?;
    Ok(Json(updated))
}

fn task_command_failure(failure: CommandError) -> ApiError {
    map_command_error_with(
        failure,
        ForbiddenMapping::PermissionName,
        IdempotencyMapping::Conflict,
        |other| match other {
            CommandError::Zone(zone) => zone_failure(zone),
            CommandError::Task(error) => task_error_to_api(error),
            other => ApiError::internal(format!("unexpected task error: {other:?}")),
        },
    )
}

fn task_error_to_api(error: TaskError) -> ApiError {
    match error {
        TaskError::UnknownOffice
        | TaskError::UnknownPatient
        | TaskError::UnknownTask
        | TaskError::UnknownUser
        | TaskError::UnknownRole
        | TaskError::UnknownEntity => ApiError::NotFound,
        TaskError::PatientNotActive => {
            refusal("patient_not_active", "This patient record is not active.")
        }
        TaskError::TitleRequired => refusal("title_required", "Enter a task title."),
        TaskError::ReasonRequired => refusal(
            "reason_required",
            "Enter a reason for cancelling this task.",
        ),
        TaskError::EntityPairingInvalid => refusal(
            "entity_pairing_invalid",
            "Entity kind, entity id, and patient do not match.",
        ),
        TaskError::AssigneeConflict => refusal(
            "assignee_conflict",
            "Assign a task to a staff member or a role, not both.",
        ),
        TaskError::SnoozeDateMustBeFuture => refusal(
            "snooze_date_must_be_future",
            "Snooze date must be after today.",
        ),
        TaskError::Lifecycle(TaskRefusal::AlreadyOpen) => {
            refusal("task_already_open", "This task is already open.")
        }
        TaskError::Lifecycle(TaskRefusal::AlreadyCompleted) => refusal(
            "task_already_completed",
            "This task is already completed. Reopen it first.",
        ),
        TaskError::Lifecycle(TaskRefusal::AlreadyCancelled) => refusal(
            "task_already_cancelled",
            "This task is cancelled. Reopen it first.",
        ),
        TaskError::Zone(zone) => zone_failure(zone),
        TaskError::Database(database) => ApiError::internal(database),
    }
}
