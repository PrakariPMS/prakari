use alloc::string::String;
use alloc::vec::Vec;

use crate::sql_names::sql_names;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskState {
    Open,
    Snoozed,
    Completed,
    Cancelled,
}

impl TaskState {
    pub const ALL: [TaskState; 4] = [Self::Open, Self::Snoozed, Self::Completed, Self::Cancelled];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => OPEN_STATUS,
            Self::Snoozed => SNOOZED_STATUS,
            Self::Completed => COMPLETED_STATUS,
            Self::Cancelled => CANCELLED_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            OPEN_STATUS => Some(Self::Open),
            SNOOZED_STATUS => Some(Self::Snoozed),
            COMPLETED_STATUS => Some(Self::Completed),
            CANCELLED_STATUS => Some(Self::Cancelled),
            _ => None,
        }
    }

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

    pub fn sql_list(predicate: fn(Self) -> bool) -> String {
        sql_names(&Self::ALL, predicate, Self::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskEvent {
    Assign,
    Snooze,
    Reopen,
    Complete,
    Cancel,
}

impl TaskEvent {
    pub const ALL: [TaskEvent; 5] = [
        Self::Assign,
        Self::Snooze,
        Self::Reopen,
        Self::Complete,
        Self::Cancel,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Assign => ASSIGN_ACTION,
            Self::Snooze => SNOOZE_ACTION,
            Self::Reopen => REOPEN_ACTION,
            Self::Complete => COMPLETE_ACTION,
            Self::Cancel => CANCEL_ACTION,
        }
    }

    pub const fn event_type_str(self) -> &'static str {
        match self {
            Self::Assign => ASSIGNED_EVENT_TYPE,
            Self::Snooze => SNOOZED_EVENT_TYPE,
            Self::Reopen => REOPENED_EVENT_TYPE,
            Self::Complete => COMPLETED_EVENT_TYPE,
            Self::Cancel => CANCELLED_EVENT_TYPE,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == stored)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskAction {
    Assign,
    Snooze,
    Reopen,
    Complete,
    Cancel,
}

impl TaskAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Assign => ASSIGN_ACTION,
            Self::Snooze => SNOOZE_ACTION,
            Self::Reopen => REOPEN_ACTION,
            Self::Complete => COMPLETE_ACTION,
            Self::Cancel => CANCEL_ACTION,
        }
    }

    const fn from_event(event: TaskEvent) -> Self {
        match event {
            TaskEvent::Assign => Self::Assign,
            TaskEvent::Snooze => Self::Snooze,
            TaskEvent::Reopen => Self::Reopen,
            TaskEvent::Complete => Self::Complete,
            TaskEvent::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskPriority {
    Fyi,
    Important,
    Urgent,
}

impl TaskPriority {
    pub const ALL: [TaskPriority; 3] = [Self::Fyi, Self::Important, Self::Urgent];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fyi => FYI_PRIORITY,
            Self::Important => IMPORTANT_PRIORITY,
            Self::Urgent => URGENT_PRIORITY,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            FYI_PRIORITY => Some(Self::Fyi),
            IMPORTANT_PRIORITY => Some(Self::Important),
            URGENT_PRIORITY => Some(Self::Urgent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskEntityKind {
    Patient,
    Appointment,
    Claim,
    TreatmentPlan,
    LabCase,
    WebSubmission,
    None,
}

impl TaskEntityKind {
    pub const ALL: [TaskEntityKind; 7] = [
        Self::Patient,
        Self::Appointment,
        Self::Claim,
        Self::TreatmentPlan,
        Self::LabCase,
        Self::WebSubmission,
        Self::None,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Patient => PATIENT_ENTITY_KIND,
            Self::Appointment => APPOINTMENT_ENTITY_KIND,
            Self::Claim => CLAIM_ENTITY_KIND,
            Self::TreatmentPlan => TREATMENT_PLAN_ENTITY_KIND,
            Self::LabCase => LAB_CASE_ENTITY_KIND,
            Self::WebSubmission => WEB_SUBMISSION_ENTITY_KIND,
            Self::None => NONE_ENTITY_KIND,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            PATIENT_ENTITY_KIND => Some(Self::Patient),
            APPOINTMENT_ENTITY_KIND => Some(Self::Appointment),
            CLAIM_ENTITY_KIND => Some(Self::Claim),
            TREATMENT_PLAN_ENTITY_KIND => Some(Self::TreatmentPlan),
            LAB_CASE_ENTITY_KIND => Some(Self::LabCase),
            WEB_SUBMISSION_ENTITY_KIND => Some(Self::WebSubmission),
            NONE_ENTITY_KIND => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRefusal {
    AlreadyOpen,
    AlreadyCompleted,
    AlreadyCancelled,
}

impl core::fmt::Display for TaskRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::AlreadyOpen => "task is already open",
            Self::AlreadyCompleted => "task is already completed",
            Self::AlreadyCancelled => "task is already cancelled",
        })
    }
}

impl core::error::Error for TaskRefusal {}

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
        .map(TaskAction::from_event)
        .collect()
}
