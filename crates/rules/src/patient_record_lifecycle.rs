use alloc::vec::Vec;

pub const ACTIVE_RECORD_STATE: &str = "active";
pub const ENTERED_IN_ERROR_RECORD_STATE: &str = "entered_in_error";
pub const MERGED_RECORD_STATE: &str = "merged";

pub const MERGE_EVENT: &str = "merge";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PatientRecordState {
    Active,
    EnteredInError,
    Merged,
}

impl PatientRecordState {
    pub const ALL: [PatientRecordState; 3] = [Self::Active, Self::EnteredInError, Self::Merged];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => ACTIVE_RECORD_STATE,
            Self::EnteredInError => ENTERED_IN_ERROR_RECORD_STATE,
            Self::Merged => MERGED_RECORD_STATE,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            ACTIVE_RECORD_STATE => Some(Self::Active),
            ENTERED_IN_ERROR_RECORD_STATE => Some(Self::EnteredInError),
            MERGED_RECORD_STATE => Some(Self::Merged),
            _ => None,
        }
    }

    pub const fn is_active(self) -> bool {
        match self {
            Self::Active => true,
            Self::EnteredInError | Self::Merged => false,
        }
    }

    pub const fn is_merged(self) -> bool {
        match self {
            Self::Merged => true,
            Self::Active | Self::EnteredInError => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PatientRecordEvent {
    Merge,
}

impl PatientRecordEvent {
    pub const ALL: [PatientRecordEvent; 1] = [Self::Merge];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => MERGE_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PatientRecordAction {
    Merge,
}

impl PatientRecordAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => MERGE_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatientMergeCtx {
    pub same_patient: bool,
    pub target_state: PatientRecordState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatientRecordRefusal {
    CannotMergeIntoSelf,
    SourceAlreadyMerged,
    SourceNotActive,
    TargetAlreadyMerged,
    TargetNotActive,
}

impl core::fmt::Display for PatientRecordRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::CannotMergeIntoSelf => "cannot merge a patient into itself",
            Self::SourceAlreadyMerged => "source patient is already merged",
            Self::SourceNotActive => "source patient is not active",
            Self::TargetAlreadyMerged => "target patient is already merged",
            Self::TargetNotActive => "target patient is not active",
        })
    }
}

impl core::error::Error for PatientRecordRefusal {}

pub fn transition(
    source_state: PatientRecordState,
    event: PatientRecordEvent,
    ctx: &PatientMergeCtx,
) -> Result<PatientRecordState, PatientRecordRefusal> {
    match (source_state, event) {
        (PatientRecordState::Merged, PatientRecordEvent::Merge) => {
            Err(PatientRecordRefusal::SourceAlreadyMerged)
        }
        (PatientRecordState::EnteredInError, PatientRecordEvent::Merge) => {
            Err(PatientRecordRefusal::SourceNotActive)
        }
        (PatientRecordState::Active, PatientRecordEvent::Merge) => {
            if ctx.same_patient {
                return Err(PatientRecordRefusal::CannotMergeIntoSelf);
            }
            match ctx.target_state {
                PatientRecordState::Active => Ok(PatientRecordState::Merged),
                PatientRecordState::Merged => Err(PatientRecordRefusal::TargetAlreadyMerged),
                PatientRecordState::EnteredInError => Err(PatientRecordRefusal::TargetNotActive),
            }
        }
    }
}

pub fn allowed_actions(state: PatientRecordState) -> Vec<PatientRecordAction> {
    let valid_merge = PatientMergeCtx {
        same_patient: false,
        target_state: PatientRecordState::Active,
    };
    if transition(state, PatientRecordEvent::Merge, &valid_merge).is_ok() {
        alloc::vec![PatientRecordAction::Merge]
    } else {
        Vec::new()
    }
}
