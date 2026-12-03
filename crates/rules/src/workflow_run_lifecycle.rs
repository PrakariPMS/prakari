use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRunState {
    Pending,
    Running,
    WaitingDelay,
    AwaitingApproval,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

impl WorkflowRunState {
    pub const ALL: [Self; 8] = [
        Self::Pending,
        Self::Running,
        Self::WaitingDelay,
        Self::AwaitingApproval,
        Self::Completed,
        Self::Skipped,
        Self::Failed,
        Self::Cancelled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::WaitingDelay => "waiting_delay",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRunEvent {
    Start,
    Delay,
    RequireApproval,
    Approve,
    Reject,
    Complete,
    Skip,
    Fail,
    Retry,
    Cancel,
}

impl WorkflowRunEvent {
    pub const ALL: [Self; 10] = [
        Self::Start,
        Self::Delay,
        Self::RequireApproval,
        Self::Approve,
        Self::Reject,
        Self::Complete,
        Self::Skip,
        Self::Fail,
        Self::Retry,
        Self::Cancel,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRunAction {
    Start,
    Delay,
    RequireApproval,
    Approve,
    Reject,
    Complete,
    Skip,
    Fail,
    Retry,
    Cancel,
}

impl WorkflowRunAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Delay => "delay",
            Self::RequireApproval => "require_approval",
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Complete => "complete",
            Self::Skip => "skip",
            Self::Fail => "fail",
            Self::Retry => "retry",
            Self::Cancel => "cancel",
        }
    }
}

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
    let mut actions = Vec::new();
    for event in WorkflowRunEvent::ALL {
        if transition(state, event).is_ok() {
            actions.push(match event {
                WorkflowRunEvent::Start => WorkflowRunAction::Start,
                WorkflowRunEvent::Delay => WorkflowRunAction::Delay,
                WorkflowRunEvent::RequireApproval => WorkflowRunAction::RequireApproval,
                WorkflowRunEvent::Approve => WorkflowRunAction::Approve,
                WorkflowRunEvent::Reject => WorkflowRunAction::Reject,
                WorkflowRunEvent::Complete => WorkflowRunAction::Complete,
                WorkflowRunEvent::Skip => WorkflowRunAction::Skip,
                WorkflowRunEvent::Fail => WorkflowRunAction::Fail,
                WorkflowRunEvent::Retry => WorkflowRunAction::Retry,
                WorkflowRunEvent::Cancel => WorkflowRunAction::Cancel,
            });
        }
    }
    actions
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowStepState {
    Pending,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

impl WorkflowStepState {
    pub const ALL: [Self; 5] = [
        Self::Pending,
        Self::Completed,
        Self::Skipped,
        Self::Failed,
        Self::Cancelled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowStepEvent {
    Complete,
    Skip,
    Fail,
    Retry,
    Cancel,
}

impl WorkflowStepEvent {
    pub const ALL: [Self; 5] = [
        Self::Complete,
        Self::Skip,
        Self::Fail,
        Self::Retry,
        Self::Cancel,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowStepAction {
    Complete,
    Skip,
    Fail,
    Retry,
    Cancel,
}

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
    let mut actions = Vec::new();
    for event in WorkflowStepEvent::ALL {
        if step_transition(state, event).is_ok() {
            actions.push(match event {
                WorkflowStepEvent::Complete => WorkflowStepAction::Complete,
                WorkflowStepEvent::Skip => WorkflowStepAction::Skip,
                WorkflowStepEvent::Fail => WorkflowStepAction::Fail,
                WorkflowStepEvent::Retry => WorkflowStepAction::Retry,
                WorkflowStepEvent::Cancel => WorkflowStepAction::Cancel,
            });
        }
    }
    actions
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowApprovalState {
    Pending,
    Approved,
    Rejected,
    Expired,
}

impl WorkflowApprovalState {
    pub const ALL: [Self; 4] = [Self::Pending, Self::Approved, Self::Rejected, Self::Expired];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowApprovalEvent {
    Approve,
    Reject,
    Expire,
}

impl WorkflowApprovalEvent {
    pub const ALL: [Self; 3] = [Self::Approve, Self::Reject, Self::Expire];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowApprovalAction {
    Approve,
    Reject,
    Expire,
}

impl WorkflowApprovalAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Expire => "expire",
        }
    }
}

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
    let mut actions = Vec::new();
    for event in WorkflowApprovalEvent::ALL {
        if approval_transition(state, event).is_ok() {
            actions.push(match event {
                WorkflowApprovalEvent::Approve => WorkflowApprovalAction::Approve,
                WorkflowApprovalEvent::Reject => WorkflowApprovalAction::Reject,
                WorkflowApprovalEvent::Expire => WorkflowApprovalAction::Expire,
            });
        }
    }
    actions
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowAlertState {
    Active,
    Acknowledged,
    Dismissed,
}

impl WorkflowAlertState {
    pub const ALL: [Self; 3] = [Self::Active, Self::Acknowledged, Self::Dismissed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Acknowledged => "acknowledged",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowAlertEvent {
    Acknowledge,
    Dismiss,
}

impl WorkflowAlertEvent {
    pub const ALL: [Self; 2] = [Self::Acknowledge, Self::Dismiss];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowAlertAction {
    Acknowledge,
    Dismiss,
}

impl WorkflowAlertAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Acknowledge => "acknowledge",
            Self::Dismiss => "dismiss",
        }
    }
}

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
    let mut actions = Vec::new();
    for event in WorkflowAlertEvent::ALL {
        if alert_transition(state, event).is_ok() {
            actions.push(match event {
                WorkflowAlertEvent::Acknowledge => WorkflowAlertAction::Acknowledge,
                WorkflowAlertEvent::Dismiss => WorkflowAlertAction::Dismiss,
            });
        }
    }
    actions
}
