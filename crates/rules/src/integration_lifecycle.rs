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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntegrationStatus {
    Healthy,
    Failing,
    Paused,
}

impl IntegrationStatus {
    pub const ALL: [IntegrationStatus; 3] = [Self::Healthy, Self::Failing, Self::Paused];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => HEALTHY_STATUS,
            Self::Failing => FAILING_STATUS,
            Self::Paused => PAUSED_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            HEALTHY_STATUS => Some(Self::Healthy),
            FAILING_STATUS => Some(Self::Failing),
            PAUSED_STATUS => Some(Self::Paused),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntegrationEvent {
    SyncSucceeded,
    SyncFailed,
    Pause,
    Resume,
}

impl IntegrationEvent {
    pub const ALL: [IntegrationEvent; 4] = [
        Self::SyncSucceeded,
        Self::SyncFailed,
        Self::Pause,
        Self::Resume,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SyncSucceeded => SYNC_SUCCEEDED_EVENT,
            Self::SyncFailed => SYNC_FAILED_EVENT,
            Self::Pause => PAUSE_EVENT,
            Self::Resume => RESUME_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntegrationAction {
    Rerun,
    Pause,
    Resume,
}

impl IntegrationAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rerun => RERUN_EVENT,
            Self::Pause => PAUSE_EVENT,
            Self::Resume => RESUME_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationRefusal {
    IntegrationPaused,
    AlreadyPaused,
    NotPaused,
}

impl core::fmt::Display for IntegrationRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::IntegrationPaused => "integration is paused",
            Self::AlreadyPaused => "integration is already paused",
            Self::NotPaused => "integration is not paused",
        })
    }
}

impl core::error::Error for IntegrationRefusal {}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncRecordStatus {
    Pending,
    Failed,
    Synced,
}

impl SyncRecordStatus {
    pub const ALL: [SyncRecordStatus; 3] = [Self::Pending, Self::Failed, Self::Synced];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => PENDING_RECORD_STATUS,
            Self::Failed => FAILED_RECORD_STATUS,
            Self::Synced => SYNCED_RECORD_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            PENDING_RECORD_STATUS => Some(Self::Pending),
            FAILED_RECORD_STATUS => Some(Self::Failed),
            SYNCED_RECORD_STATUS => Some(Self::Synced),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncRecordEvent {
    SyncSucceeded,
    SyncFailed,
    Rerun,
}

impl SyncRecordEvent {
    pub const ALL: [SyncRecordEvent; 3] = [Self::SyncSucceeded, Self::SyncFailed, Self::Rerun];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SyncSucceeded => SYNC_SUCCEEDED_EVENT,
            Self::SyncFailed => SYNC_FAILED_EVENT,
            Self::Rerun => RERUN_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncRecordAction {
    Rerun,
}

impl SyncRecordAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rerun => RERUN_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRecordRefusal {
    AlreadySynced,
}

impl core::fmt::Display for SyncRecordRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::AlreadySynced => "sync record is already synced",
        })
    }
}

impl core::error::Error for SyncRecordRefusal {}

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
