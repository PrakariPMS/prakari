use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowRuleState {
        Draft => "draft",
        PendingApproval => "pending_approval",
        Active => "active",
        Paused => "paused",
        Archived => "archived",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WorkflowRuleEvent {
        SubmitForApproval => "submit_for_approval",
        Approve => "approve",
        Reject => "reject",
        Activate => "activate",
        Pause => "pause",
        Resume => "resume",
        Rollback => "rollback",
        Archive => "archive",
    }
}

pub type WorkflowRuleAction = WorkflowRuleEvent;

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
    WorkflowRuleEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event).is_ok())
        .collect()
}
