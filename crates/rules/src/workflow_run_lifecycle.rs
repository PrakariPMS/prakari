use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowRunState {
        Pending => "pending",
        Running => "running",
        WaitingDelay => "waiting_delay",
        AwaitingApproval => "awaiting_approval",
        Completed => "completed",
        Skipped => "skipped",
        Failed => "failed",
        Cancelled => "cancelled",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowRunEvent {
        Start => "start",
        Delay => "delay",
        RequireApproval => "require_approval",
        Approve => "approve",
        Reject => "reject",
        Complete => "complete",
        Skip => "skip",
        Fail => "fail",
        Retry => "retry",
        Cancel => "cancel",
    }
}

pub type WorkflowRunAction = WorkflowRunEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRunRefusal {
    InvalidTransition,
    AlreadyTerminal,
}

pub fn transition(
    state: WorkflowRunState,
    event: WorkflowRunEvent,
) -> Result<WorkflowRunState, WorkflowRunRefusal> {
    match (state, event) {
        (WorkflowRunState::Pending, WorkflowRunEvent::Start) => Ok(WorkflowRunState::Running),
        (WorkflowRunState::Pending, WorkflowRunEvent::Skip) => Ok(WorkflowRunState::Skipped),
        (WorkflowRunState::Pending, WorkflowRunEvent::Cancel) => Ok(WorkflowRunState::Cancelled),
        (WorkflowRunState::Pending, WorkflowRunEvent::Fail) => Ok(WorkflowRunState::Failed),
        (WorkflowRunState::Pending, _) => Err(WorkflowRunRefusal::InvalidTransition),

        (WorkflowRunState::Running, WorkflowRunEvent::Delay) => Ok(WorkflowRunState::WaitingDelay),
        (WorkflowRunState::Running, WorkflowRunEvent::RequireApproval) => {
            Ok(WorkflowRunState::AwaitingApproval)
        }
        (WorkflowRunState::Running, WorkflowRunEvent::Complete) => Ok(WorkflowRunState::Completed),
        (WorkflowRunState::Running, WorkflowRunEvent::Skip) => Ok(WorkflowRunState::Skipped),
        (WorkflowRunState::Running, WorkflowRunEvent::Fail) => Ok(WorkflowRunState::Failed),
        (WorkflowRunState::Running, WorkflowRunEvent::Cancel) => Ok(WorkflowRunState::Cancelled),
        (WorkflowRunState::Running, _) => Err(WorkflowRunRefusal::InvalidTransition),

        (WorkflowRunState::WaitingDelay, WorkflowRunEvent::Start) => Ok(WorkflowRunState::Running),
        (WorkflowRunState::WaitingDelay, WorkflowRunEvent::Skip) => Ok(WorkflowRunState::Skipped),
        (WorkflowRunState::WaitingDelay, WorkflowRunEvent::Cancel) => {
            Ok(WorkflowRunState::Cancelled)
        }
        (WorkflowRunState::WaitingDelay, WorkflowRunEvent::Fail) => Ok(WorkflowRunState::Failed),
        (WorkflowRunState::WaitingDelay, _) => Err(WorkflowRunRefusal::InvalidTransition),

        (WorkflowRunState::AwaitingApproval, WorkflowRunEvent::Approve) => {
            Ok(WorkflowRunState::Running)
        }
        (WorkflowRunState::AwaitingApproval, WorkflowRunEvent::Reject) => {
            Ok(WorkflowRunState::Cancelled)
        }
        (WorkflowRunState::AwaitingApproval, WorkflowRunEvent::Cancel) => {
            Ok(WorkflowRunState::Cancelled)
        }
        (WorkflowRunState::AwaitingApproval, WorkflowRunEvent::Fail) => {
            Ok(WorkflowRunState::Failed)
        }
        (WorkflowRunState::AwaitingApproval, _) => Err(WorkflowRunRefusal::InvalidTransition),

        (WorkflowRunState::Failed, WorkflowRunEvent::Retry) => Ok(WorkflowRunState::Running),
        (WorkflowRunState::Failed, WorkflowRunEvent::Cancel) => Ok(WorkflowRunState::Cancelled),
        (WorkflowRunState::Failed, _) => Err(WorkflowRunRefusal::InvalidTransition),

        (
            WorkflowRunState::Completed | WorkflowRunState::Skipped | WorkflowRunState::Cancelled,
            _,
        ) => Err(WorkflowRunRefusal::AlreadyTerminal),
    }
}

pub fn allowed_actions(state: WorkflowRunState) -> Vec<WorkflowRunAction> {
    WorkflowRunEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event).is_ok())
        .collect()
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowStepState {
        Pending => "pending",
        Completed => "completed",
        Skipped => "skipped",
        Failed => "failed",
        Cancelled => "cancelled",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowStepEvent {
        Complete,
        Skip,
        Fail,
        Retry,
        Cancel,
    }
}

pub type WorkflowStepAction = WorkflowStepEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowStepRefusal {
    InvalidTransition,
    AlreadyTerminal,
}

pub fn step_transition(
    state: WorkflowStepState,
    event: WorkflowStepEvent,
) -> Result<WorkflowStepState, WorkflowStepRefusal> {
    match (state, event) {
        (WorkflowStepState::Pending, WorkflowStepEvent::Complete) => {
            Ok(WorkflowStepState::Completed)
        }
        (WorkflowStepState::Pending, WorkflowStepEvent::Skip) => Ok(WorkflowStepState::Skipped),
        (WorkflowStepState::Pending, WorkflowStepEvent::Fail) => Ok(WorkflowStepState::Failed),
        (WorkflowStepState::Pending, WorkflowStepEvent::Cancel) => Ok(WorkflowStepState::Cancelled),
        (WorkflowStepState::Pending, WorkflowStepEvent::Retry) => {
            Err(WorkflowStepRefusal::InvalidTransition)
        }

        (WorkflowStepState::Failed, WorkflowStepEvent::Retry) => Ok(WorkflowStepState::Pending),
        (WorkflowStepState::Failed, WorkflowStepEvent::Cancel) => Ok(WorkflowStepState::Cancelled),
        (WorkflowStepState::Failed, _) => Err(WorkflowStepRefusal::InvalidTransition),

        (
            WorkflowStepState::Completed
            | WorkflowStepState::Skipped
            | WorkflowStepState::Cancelled,
            _,
        ) => Err(WorkflowStepRefusal::AlreadyTerminal),
    }
}

pub fn step_allowed_actions(state: WorkflowStepState) -> Vec<WorkflowStepAction> {
    WorkflowStepEvent::ALL
        .into_iter()
        .filter(|event| step_transition(state, *event).is_ok())
        .collect()
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowApprovalState {
        Pending => "pending",
        Approved => "approved",
        Rejected => "rejected",
        Expired => "expired",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowApprovalEvent {
        Approve => "approve",
        Reject => "reject",
        Expire => "expire",
    }
}

pub type WorkflowApprovalAction = WorkflowApprovalEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowApprovalRefusal {
    AlreadyDecided,
}

pub fn approval_transition(
    state: WorkflowApprovalState,
    event: WorkflowApprovalEvent,
) -> Result<WorkflowApprovalState, WorkflowApprovalRefusal> {
    match (state, event) {
        (WorkflowApprovalState::Pending, WorkflowApprovalEvent::Approve) => {
            Ok(WorkflowApprovalState::Approved)
        }
        (WorkflowApprovalState::Pending, WorkflowApprovalEvent::Reject) => {
            Ok(WorkflowApprovalState::Rejected)
        }
        (WorkflowApprovalState::Pending, WorkflowApprovalEvent::Expire) => {
            Ok(WorkflowApprovalState::Expired)
        }
        (
            WorkflowApprovalState::Approved
            | WorkflowApprovalState::Rejected
            | WorkflowApprovalState::Expired,
            _,
        ) => Err(WorkflowApprovalRefusal::AlreadyDecided),
    }
}

pub fn approval_allowed_actions(state: WorkflowApprovalState) -> Vec<WorkflowApprovalAction> {
    WorkflowApprovalEvent::ALL
        .into_iter()
        .filter(|event| approval_transition(state, *event).is_ok())
        .collect()
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowAlertState {
        Active => "active",
        Acknowledged => "acknowledged",
        Dismissed => "dismissed",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowAlertEvent {
        Acknowledge => "acknowledge",
        Dismiss => "dismiss",
    }
}

pub type WorkflowAlertAction = WorkflowAlertEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowAlertRefusal {
    AlreadyResolved,
}

pub fn alert_transition(
    state: WorkflowAlertState,
    event: WorkflowAlertEvent,
) -> Result<WorkflowAlertState, WorkflowAlertRefusal> {
    match (state, event) {
        (WorkflowAlertState::Active, WorkflowAlertEvent::Acknowledge) => {
            Ok(WorkflowAlertState::Acknowledged)
        }
        (WorkflowAlertState::Active, WorkflowAlertEvent::Dismiss) => {
            Ok(WorkflowAlertState::Dismissed)
        }
        (WorkflowAlertState::Acknowledged | WorkflowAlertState::Dismissed, _) => {
            Err(WorkflowAlertRefusal::AlreadyResolved)
        }
    }
}

pub fn alert_allowed_actions(state: WorkflowAlertState) -> Vec<WorkflowAlertAction> {
    WorkflowAlertEvent::ALL
        .into_iter()
        .filter(|event| alert_transition(state, *event).is_ok())
        .collect()
}
