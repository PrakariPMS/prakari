use alloc::vec::Vec;

pub const ACTIVE_RECORD_STATE: &str = "active";
pub const ENTERED_IN_ERROR_RECORD_STATE: &str = "entered_in_error";
pub const MERGED_RECORD_STATE: &str = "merged";

pub const MERGE_EVENT: &str = "merge";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum PatientRecordState {
        Active => ACTIVE_RECORD_STATE,
        EnteredInError => ENTERED_IN_ERROR_RECORD_STATE,
        Merged => MERGED_RECORD_STATE,
    }
}

impl PatientRecordState {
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

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum PatientRecordEvent {
        Merge => MERGE_EVENT,
    }
}

pub type PatientRecordAction = PatientRecordEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatientMergeCtx {
    pub same_patient: bool,
    pub target_state: PatientRecordState,
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PatientRecordRefusal: error {
        CannotMergeIntoSelf => "cannot merge a patient into itself",
        SourceAlreadyMerged => "source patient is already merged",
        SourceNotActive => "source patient is not active",
        TargetAlreadyMerged => "target patient is already merged",
        TargetNotActive => "target patient is not active",
    }
}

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
