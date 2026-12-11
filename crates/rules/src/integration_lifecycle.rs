use alloc::vec::Vec;

pub const HEALTHY_STATUS: &str = "healthy";
pub const FAILING_STATUS: &str = "failing";
pub const PAUSED_STATUS: &str = "paused";

pub const SYNC_SUCCEEDED_EVENT: &str = "sync_succeeded";
pub const SYNC_FAILED_EVENT: &str = "sync_failed";
pub const PAUSE_EVENT: &str = "pause";
pub const RESUME_EVENT: &str = "resume";

pub const PENDING_RECORD_STATUS: &str = "pending";
pub const FAILED_RECORD_STATUS: &str = "failed";
pub const SYNCED_RECORD_STATUS: &str = "synced";

pub const RERUN_EVENT: &str = "rerun";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum IntegrationStatus {
        Healthy => HEALTHY_STATUS,
        Failing => FAILING_STATUS,
        Paused => PAUSED_STATUS,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum IntegrationEvent {
        SyncSucceeded => SYNC_SUCCEEDED_EVENT,
        SyncFailed => SYNC_FAILED_EVENT,
        Pause => PAUSE_EVENT,
        Resume => RESUME_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum IntegrationAction {
        Rerun => RERUN_EVENT,
        Pause => PAUSE_EVENT,
        Resume => RESUME_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum IntegrationRefusal: error {
        IntegrationPaused => "integration is paused",
        AlreadyPaused => "integration is already paused",
        NotPaused => "integration is not paused",
    }
}

pub fn transition(
    state: IntegrationStatus,
    event: IntegrationEvent,
) -> Result<IntegrationStatus, IntegrationRefusal> {
    use IntegrationEvent::{Pause, Resume, SyncFailed, SyncSucceeded};
    use IntegrationStatus::{Failing, Healthy, Paused};
    match (state, event) {
        (Healthy | Failing, SyncSucceeded) => Ok(Healthy),
        (Healthy | Failing, SyncFailed) => Ok(Failing),
        (Healthy | Failing, Pause) => Ok(Paused),
        (Healthy | Failing, Resume) => Err(IntegrationRefusal::NotPaused),
        (Paused, SyncSucceeded | SyncFailed) => Err(IntegrationRefusal::IntegrationPaused),
        (Paused, Pause) => Err(IntegrationRefusal::AlreadyPaused),
        (Paused, Resume) => Ok(Healthy),
    }
}

pub fn allowed_actions(state: IntegrationStatus) -> Vec<IntegrationAction> {
    match state {
        IntegrationStatus::Healthy => alloc::vec![IntegrationAction::Pause],
        IntegrationStatus::Failing => {
            alloc::vec![IntegrationAction::Rerun, IntegrationAction::Pause]
        }
        IntegrationStatus::Paused => alloc::vec![IntegrationAction::Resume],
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum SyncRecordStatus {
        Pending => PENDING_RECORD_STATUS,
        Failed => FAILED_RECORD_STATUS,
        Synced => SYNCED_RECORD_STATUS,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum SyncRecordEvent {
        SyncSucceeded => SYNC_SUCCEEDED_EVENT,
        SyncFailed => SYNC_FAILED_EVENT,
        Rerun => RERUN_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum SyncRecordAction {
        Rerun => RERUN_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SyncRecordRefusal: error {
        AlreadySynced => "sync record is already synced",
    }
}

pub fn sync_record_transition(
    state: SyncRecordStatus,
    event: SyncRecordEvent,
) -> Result<SyncRecordStatus, SyncRecordRefusal> {
    use SyncRecordEvent::{Rerun, SyncFailed, SyncSucceeded};
    use SyncRecordStatus::{Failed, Pending, Synced};
    match (state, event) {
        (Pending | Failed, SyncSucceeded | Rerun) => Ok(Synced),
        (Pending | Failed, SyncFailed) => Ok(Failed),
        (Synced, _) => Err(SyncRecordRefusal::AlreadySynced),
    }
}

pub fn sync_record_allowed_actions(state: SyncRecordStatus) -> Vec<SyncRecordAction> {
    match state {
        SyncRecordStatus::Pending | SyncRecordStatus::Failed => {
            alloc::vec![SyncRecordAction::Rerun]
        }
        SyncRecordStatus::Synced => Vec::new(),
    }
}
