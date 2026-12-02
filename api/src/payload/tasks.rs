use prakari::dates::date_text;
use prakari::tasks::{
    StaffTaskDetail, StaffTaskEventView, StaffTaskView, TaskAction, TaskEntityKind, TaskPriority,
    TaskState,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriorityPayload {
    Fyi,
    Important,
    Urgent,
}

impl From<TaskPriority> for TaskPriorityPayload {
    fn from(priority: TaskPriority) -> Self {
        match priority {
            TaskPriority::Fyi => Self::Fyi,
            TaskPriority::Important => Self::Important,
            TaskPriority::Urgent => Self::Urgent,
        }
    }
}

impl From<TaskPriorityPayload> for TaskPriority {
    fn from(priority: TaskPriorityPayload) -> Self {
        match priority {
            TaskPriorityPayload::Fyi => Self::Fyi,
            TaskPriorityPayload::Important => Self::Important,
            TaskPriorityPayload::Urgent => Self::Urgent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatePayload {
    Open,
    Snoozed,
    Completed,
    Cancelled,
}

impl From<TaskState> for TaskStatePayload {
    fn from(state: TaskState) -> Self {
        match state {
            TaskState::Open => Self::Open,
            TaskState::Snoozed => Self::Snoozed,
            TaskState::Completed => Self::Completed,
            TaskState::Cancelled => Self::Cancelled,
        }
    }
}

impl From<TaskStatePayload> for TaskState {
    fn from(state: TaskStatePayload) -> Self {
        match state {
            TaskStatePayload::Open => Self::Open,
            TaskStatePayload::Snoozed => Self::Snoozed,
            TaskStatePayload::Completed => Self::Completed,
            TaskStatePayload::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskEntityKindPayload {
    Patient,
    Appointment,
    Claim,
    TreatmentPlan,
    LabCase,
    WebSubmission,
    None,
}

impl From<TaskEntityKind> for TaskEntityKindPayload {
    fn from(kind: TaskEntityKind) -> Self {
        match kind {
            TaskEntityKind::Patient => Self::Patient,
            TaskEntityKind::Appointment => Self::Appointment,
            TaskEntityKind::Claim => Self::Claim,
            TaskEntityKind::TreatmentPlan => Self::TreatmentPlan,
            TaskEntityKind::LabCase => Self::LabCase,
            TaskEntityKind::WebSubmission => Self::WebSubmission,
            TaskEntityKind::None => Self::None,
        }
    }
}

impl From<TaskEntityKindPayload> for TaskEntityKind {
    fn from(kind: TaskEntityKindPayload) -> Self {
        match kind {
            TaskEntityKindPayload::Patient => Self::Patient,
            TaskEntityKindPayload::Appointment => Self::Appointment,
            TaskEntityKindPayload::Claim => Self::Claim,
            TaskEntityKindPayload::TreatmentPlan => Self::TreatmentPlan,
            TaskEntityKindPayload::LabCase => Self::LabCase,
            TaskEntityKindPayload::WebSubmission => Self::WebSubmission,
            TaskEntityKindPayload::None => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskActionPayload {
    Assign,
    Snooze,
    Reopen,
    Complete,
    Cancel,
}

impl From<TaskAction> for TaskActionPayload {
    fn from(action: TaskAction) -> Self {
        match action {
            TaskAction::Assign => Self::Assign,
            TaskAction::Snooze => Self::Snooze,
            TaskAction::Reopen => Self::Reopen,
            TaskAction::Complete => Self::Complete,
            TaskAction::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateStaffTaskRequest {
    pub idempotency_key: String,
    pub office_id: String,
    #[serde(default)]
    pub patient_id: Option<String>,
    #[serde(default)]
    pub entity_kind: Option<TaskEntityKindPayload>,
    #[serde(default)]
    pub entity_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub priority: Option<TaskPriorityPayload>,
    #[serde(default)]
    pub assigned_user_id: Option<String>,
    #[serde(default)]
    pub assigned_role_id: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AssignStaffTaskRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub assigned_user_id: Option<String>,
    #[serde(default)]
    pub assigned_role_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SnoozeStaffTaskRequest {
    pub idempotency_key: String,
    pub snoozed_until: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReopenStaffTaskRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CompleteStaffTaskRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub completion_note: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CancelStaffTaskRequest {
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct StaffTaskPayload {
    pub id: String,
    pub practice_id: String,
    pub office_id: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub entity_kind: TaskEntityKindPayload,
    pub entity_id: Option<String>,
    pub title: String,
    pub notes: Option<String>,
    pub priority: TaskPriorityPayload,
    pub status: TaskStatePayload,
    pub actionable: bool,
    pub overdue: bool,
    pub assigned_user_id: Option<String>,
    pub assigned_user_name: Option<String>,
    pub assigned_role_id: Option<String>,
    pub assigned_role_name: Option<String>,
    pub due_on: Option<String>,
    pub snoozed_until: Option<String>,
    pub created_by: String,
    pub created_by_name: String,
    pub created_at: String,
    pub completed_by: Option<String>,
    pub completed_by_name: Option<String>,
    pub completed_at: Option<String>,
    pub completion_note: Option<String>,
    pub allowed_actions: Vec<TaskActionPayload>,
}

impl From<StaffTaskView> for StaffTaskPayload {
    fn from(view: StaffTaskView) -> Self {
        Self {
            id: view.id,
            practice_id: view.practice_id,
            office_id: view.office_id,
            patient_id: view.patient_id,
            patient_name: view.patient_name,
            entity_kind: view.entity_kind.into(),
            entity_id: view.entity_id,
            title: view.title,
            notes: view.notes,
            priority: view.priority.into(),
            status: view.status.into(),
            actionable: view.actionable,
            overdue: view.overdue,
            assigned_user_id: view.assigned_user_id,
            assigned_user_name: view.assigned_user_name,
            assigned_role_id: view.assigned_role_id,
            assigned_role_name: view.assigned_role_name,
            due_on: view.due_on.map(|date| date_text(date.0)),
            snoozed_until: view.snoozed_until.map(|date| date_text(date.0)),
            created_by: view.created_by,
            created_by_name: view.created_by_name,
            created_at: view.created_at,
            completed_by: view.completed_by,
            completed_by_name: view.completed_by_name,
            completed_at: view.completed_at,
            completion_note: view.completion_note,
            allowed_actions: view.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct StaffTaskEventPayload {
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
    pub snoozed_until: Option<String>,
    pub note: Option<String>,
}

impl From<StaffTaskEventView> for StaffTaskEventPayload {
    fn from(view: StaffTaskEventView) -> Self {
        Self {
            id: view.id,
            position: view.position,
            event_type: view.event_type,
            occurred_at: view.occurred_at,
            user_id: view.user_id,
            user_name: view.user_name,
            assigned_user_id: view.assigned_user_id,
            assigned_user_name: view.assigned_user_name,
            assigned_role_id: view.assigned_role_id,
            assigned_role_name: view.assigned_role_name,
            snoozed_until: view.snoozed_until.map(|date| date_text(date.0)),
            note: view.note,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct StaffTaskDetailPayload {
    pub task: StaffTaskPayload,
    pub events: Vec<StaffTaskEventPayload>,
}

impl From<StaffTaskDetail> for StaffTaskDetailPayload {
    fn from(detail: StaffTaskDetail) -> Self {
        Self {
            task: detail.task.into(),
            events: detail.events.into_iter().map(Into::into).collect(),
        }
    }
}
