use alloc::vec::Vec;

pub const OPEN_STATUS: &str = "open";
pub const SNOOZED_STATUS: &str = "snoozed";
pub const COMPLETED_STATUS: &str = "completed";
pub const CANCELLED_STATUS: &str = "cancelled";

pub const CREATED_EVENT_TYPE: &str = "created";
pub const ASSIGNED_EVENT_TYPE: &str = "assigned";
pub const SNOOZED_EVENT_TYPE: &str = "snoozed";
pub const REOPENED_EVENT_TYPE: &str = "reopened";
pub const COMPLETED_EVENT_TYPE: &str = "completed";
pub const CANCELLED_EVENT_TYPE: &str = "cancelled";

pub const ASSIGN_ACTION: &str = "assign";
pub const SNOOZE_ACTION: &str = "snooze";
pub const REOPEN_ACTION: &str = "reopen";
pub const COMPLETE_ACTION: &str = "complete";
pub const CANCEL_ACTION: &str = "cancel";

pub const FYI_PRIORITY: &str = "fyi";
pub const IMPORTANT_PRIORITY: &str = "important";
pub const URGENT_PRIORITY: &str = "urgent";

pub const PATIENT_ENTITY_KIND: &str = "patient";
pub const APPOINTMENT_ENTITY_KIND: &str = "appointment";
pub const CLAIM_ENTITY_KIND: &str = "claim";
pub const TREATMENT_PLAN_ENTITY_KIND: &str = "treatment_plan";
pub const LAB_CASE_ENTITY_KIND: &str = "lab_case";
pub const WEB_SUBMISSION_ENTITY_KIND: &str = "web_submission";
pub const NONE_ENTITY_KIND: &str = "none";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum TaskState: sql_list {
        Open => OPEN_STATUS,
        Snoozed => SNOOZED_STATUS,
        Completed => COMPLETED_STATUS,
        Cancelled => CANCELLED_STATUS,
    }
}

impl TaskState {
    pub const fn is_active(self) -> bool {
        match self {
            Self::Open | Self::Snoozed => true,
            Self::Completed | Self::Cancelled => false,
        }
    }

    pub const fn is_open(self) -> bool {
        match self {
            Self::Open => true,
            Self::Snoozed | Self::Completed | Self::Cancelled => false,
        }
    }

    pub const fn is_snoozed(self) -> bool {
        match self {
            Self::Snoozed => true,
            Self::Open | Self::Completed | Self::Cancelled => false,
        }
    }

    pub const fn is_closed(self) -> bool {
        match self {
            Self::Completed | Self::Cancelled => true,
            Self::Open | Self::Snoozed => false,
        }
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum TaskEvent {
        Assign => ASSIGN_ACTION,
        Snooze => SNOOZE_ACTION,
        Reopen => REOPEN_ACTION,
        Complete => COMPLETE_ACTION,
        Cancel => CANCEL_ACTION,
    }
}

impl TaskEvent {
    pub const fn event_type_str(self) -> &'static str {
        match self {
            Self::Assign => ASSIGNED_EVENT_TYPE,
            Self::Snooze => SNOOZED_EVENT_TYPE,
            Self::Reopen => REOPENED_EVENT_TYPE,
            Self::Complete => COMPLETED_EVENT_TYPE,
            Self::Cancel => CANCELLED_EVENT_TYPE,
        }
    }
}

pub type TaskAction = TaskEvent;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum TaskPriority {
        Fyi => FYI_PRIORITY,
        Important => IMPORTANT_PRIORITY,
        Urgent => URGENT_PRIORITY,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum TaskEntityKind {
        Patient => PATIENT_ENTITY_KIND,
        Appointment => APPOINTMENT_ENTITY_KIND,
        Claim => CLAIM_ENTITY_KIND,
        TreatmentPlan => TREATMENT_PLAN_ENTITY_KIND,
        LabCase => LAB_CASE_ENTITY_KIND,
        WebSubmission => WEB_SUBMISSION_ENTITY_KIND,
        None => NONE_ENTITY_KIND,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TaskRefusal: error {
        AlreadyOpen => "task is already open",
        AlreadyCompleted => "task is already completed",
        AlreadyCancelled => "task is already cancelled",
    }
}

pub fn transition(state: TaskState, event: TaskEvent) -> Result<TaskState, TaskRefusal> {
    use TaskEvent::{Assign, Cancel, Complete, Reopen, Snooze};
    use TaskState::{Cancelled, Completed, Open, Snoozed};
    match (state, event) {
        (Open, Assign) => Ok(Open),
        (Open, Snooze) => Ok(Snoozed),
        (Open, Reopen) => Err(TaskRefusal::AlreadyOpen),
        (Open, Complete) => Ok(Completed),
        (Open, Cancel) => Ok(Cancelled),
        (Snoozed, Assign) => Ok(Snoozed),
        (Snoozed, Snooze) => Ok(Snoozed),
        (Snoozed, Reopen) => Ok(Open),
        (Snoozed, Complete) => Ok(Completed),
        (Snoozed, Cancel) => Ok(Cancelled),
        (Completed, Reopen) => Ok(Open),
        (Completed, Assign | Snooze | Complete | Cancel) => Err(TaskRefusal::AlreadyCompleted),
        (Cancelled, Reopen) => Ok(Open),
        (Cancelled, Assign | Snooze | Complete | Cancel) => Err(TaskRefusal::AlreadyCancelled),
    }
}

pub fn allowed_actions(state: TaskState) -> Vec<TaskAction> {
    TaskEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event).is_ok())
        .collect()
}
