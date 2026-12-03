use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRuleState {
    Draft,
    PendingApproval,
    Active,
    Paused,
    Archived,
}

impl WorkflowRuleState {
    pub const ALL: [Self; 5] = [
        Self::Draft,
        Self::PendingApproval,
        Self::Active,
        Self::Paused,
        Self::Archived,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::PendingApproval => "pending_approval",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Archived => "archived",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRuleEvent {
    SubmitForApproval,
    Approve,
    Reject,
    Activate,
    Pause,
    Resume,
    Rollback,
    Archive,
}

impl WorkflowRuleEvent {
    pub const ALL: [Self; 8] = [
        Self::SubmitForApproval,
        Self::Approve,
        Self::Reject,
        Self::Activate,
        Self::Pause,
        Self::Resume,
        Self::Rollback,
        Self::Archive,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkflowRuleAction {
    SubmitForApproval,
    Approve,
    Reject,
    Activate,
    Pause,
    Resume,
    Rollback,
    Archive,
}

impl WorkflowRuleAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SubmitForApproval => "submit_for_approval",
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Activate => "activate",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Rollback => "rollback",
            Self::Archive => "archive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRuleRefusal {
    NotDraft,
    NotPendingApproval,
    NotActive,
    NotPaused,
    AlreadyArchived,
    CannotRollbackDraft,
}

pub fn transition(
    state: WorkflowRuleState,
    event: WorkflowRuleEvent,
) -> Result<WorkflowRuleState, WorkflowRuleRefusal> {
    match (state, event) {
        (WorkflowRuleState::Draft, WorkflowRuleEvent::SubmitForApproval) => {
            Ok(WorkflowRuleState::PendingApproval)
        }
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Activate) => Ok(WorkflowRuleState::Active),
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Archive) => Ok(WorkflowRuleState::Archived),
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Approve | WorkflowRuleEvent::Reject) => {
            Err(WorkflowRuleRefusal::NotPendingApproval)
        }
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Pause) => Err(WorkflowRuleRefusal::NotActive),
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Resume) => {
            Err(WorkflowRuleRefusal::NotPaused)
        }
        (WorkflowRuleState::Draft, WorkflowRuleEvent::Rollback) => {
            Err(WorkflowRuleRefusal::CannotRollbackDraft)
        }

        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Approve) => {
            Ok(WorkflowRuleState::Active)
        }
        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Reject) => {
            Ok(WorkflowRuleState::Draft)
        }
        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Archive) => {
            Ok(WorkflowRuleState::Archived)
        }
        (
            WorkflowRuleState::PendingApproval,
            WorkflowRuleEvent::SubmitForApproval | WorkflowRuleEvent::Activate,
        ) => Err(WorkflowRuleRefusal::NotDraft),
        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Pause) => {
            Err(WorkflowRuleRefusal::NotActive)
        }
        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Resume) => {
            Err(WorkflowRuleRefusal::NotPaused)
        }
        (WorkflowRuleState::PendingApproval, WorkflowRuleEvent::Rollback) => {
            Err(WorkflowRuleRefusal::CannotRollbackDraft)
        }

        (WorkflowRuleState::Active, WorkflowRuleEvent::Pause) => Ok(WorkflowRuleState::Paused),
        (WorkflowRuleState::Active, WorkflowRuleEvent::Rollback) => Ok(WorkflowRuleState::Active),
        (WorkflowRuleState::Active, WorkflowRuleEvent::Archive) => Ok(WorkflowRuleState::Archived),
        (
            WorkflowRuleState::Active,
            WorkflowRuleEvent::SubmitForApproval | WorkflowRuleEvent::Activate,
        ) => Err(WorkflowRuleRefusal::NotDraft),
        (WorkflowRuleState::Active, WorkflowRuleEvent::Approve | WorkflowRuleEvent::Reject) => {
            Err(WorkflowRuleRefusal::NotPendingApproval)
        }
        (WorkflowRuleState::Active, WorkflowRuleEvent::Resume) => {
            Err(WorkflowRuleRefusal::NotPaused)
        }

        (WorkflowRuleState::Paused, WorkflowRuleEvent::Resume) => Ok(WorkflowRuleState::Active),
        (WorkflowRuleState::Paused, WorkflowRuleEvent::Rollback) => Ok(WorkflowRuleState::Paused),
        (WorkflowRuleState::Paused, WorkflowRuleEvent::Archive) => Ok(WorkflowRuleState::Archived),
        (
            WorkflowRuleState::Paused,
            WorkflowRuleEvent::SubmitForApproval | WorkflowRuleEvent::Activate,
        ) => Err(WorkflowRuleRefusal::NotDraft),
        (WorkflowRuleState::Paused, WorkflowRuleEvent::Approve | WorkflowRuleEvent::Reject) => {
            Err(WorkflowRuleRefusal::NotPendingApproval)
        }
        (WorkflowRuleState::Paused, WorkflowRuleEvent::Pause) => {
            Err(WorkflowRuleRefusal::NotActive)
        }

        (WorkflowRuleState::Archived, _) => Err(WorkflowRuleRefusal::AlreadyArchived),
    }
}

pub fn allowed_actions(state: WorkflowRuleState) -> Vec<WorkflowRuleAction> {
    let mut actions = Vec::new();
    for event in WorkflowRuleEvent::ALL {
        if transition(state, event).is_ok() {
            actions.push(match event {
                WorkflowRuleEvent::SubmitForApproval => WorkflowRuleAction::SubmitForApproval,
                WorkflowRuleEvent::Approve => WorkflowRuleAction::Approve,
                WorkflowRuleEvent::Reject => WorkflowRuleAction::Reject,
                WorkflowRuleEvent::Activate => WorkflowRuleAction::Activate,
                WorkflowRuleEvent::Pause => WorkflowRuleAction::Pause,
                WorkflowRuleEvent::Resume => WorkflowRuleAction::Resume,
                WorkflowRuleEvent::Rollback => WorkflowRuleAction::Rollback,
                WorkflowRuleEvent::Archive => WorkflowRuleAction::Archive,
            });
        }
    }
    actions
}
