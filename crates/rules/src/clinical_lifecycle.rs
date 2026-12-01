pub mod procedure_lifecycle {
    use alloc::string::String;
    use alloc::vec::Vec;

    use crate::sql_names::sql_names;

    pub const COMPLETED_STATUS: &str = "completed";
    pub const ENTERED_IN_ERROR_STATUS: &str = "entered_in_error";
    pub const COMPLETED_EVENT: &str = "completed";
    pub const REVISED_EVENT: &str = "revised";
    pub const CAUSE_REVISED_EVENT: &str = "cause_revised";
    pub const ENTERED_IN_ERROR_EVENT: &str = "entered_in_error";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ProcedureState {
        Completed,
        EnteredInError,
    }

    impl ProcedureState {
        pub const COMPLETED: &'static str = COMPLETED_STATUS;
        pub const ENTERED_IN_ERROR: &'static str = ENTERED_IN_ERROR_STATUS;
        pub const ALL: [ProcedureState; 2] = [Self::Completed, Self::EnteredInError];

        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Completed => COMPLETED_STATUS,
                Self::EnteredInError => ENTERED_IN_ERROR_STATUS,
            }
        }

        pub fn parse(text: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|state| state.as_str() == text)
        }

        pub const fn counts(self) -> bool {
            match self {
                Self::Completed => true,
                Self::EnteredInError => false,
            }
        }

        pub fn sql_list(predicate: fn(ProcedureState) -> bool) -> String {
            sql_names(&Self::ALL, predicate, ProcedureState::as_str)
        }

        pub fn sql_voided() -> String {
            Self::sql_list(|state| !state.counts())
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ProcedureEvent {
        Complete,
        Revise,
        ReviseCause,
        EnterInError,
    }

    impl ProcedureEvent {
        pub const ALL: [ProcedureEvent; 4] = [
            Self::Complete,
            Self::Revise,
            Self::ReviseCause,
            Self::EnterInError,
        ];

        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Complete => COMPLETED_EVENT,
                Self::Revise => REVISED_EVENT,
                Self::ReviseCause => CAUSE_REVISED_EVENT,
                Self::EnterInError => ENTERED_IN_ERROR_EVENT,
            }
        }

        pub fn parse(text: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|event| event.as_str() == text)
        }
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct ProcedureContext;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ProcedureRefusal {
        NoProcedure,
        AlreadyCompleted,
        EnteredInError,
    }

    impl core::fmt::Display for ProcedureRefusal {
        fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.write_str(match self {
                Self::NoProcedure => "no procedure",
                Self::AlreadyCompleted => "already completed",
                Self::EnteredInError => "entered in error",
            })
        }
    }

    impl core::error::Error for ProcedureRefusal {}

    pub fn transition(
        state: Option<ProcedureState>,
        event: ProcedureEvent,
        _ctx: &ProcedureContext,
    ) -> Result<ProcedureState, ProcedureRefusal> {
        match (state, event) {
            (None, ProcedureEvent::Complete) => Ok(ProcedureState::Completed),
            (None, _) => Err(ProcedureRefusal::NoProcedure),
            (Some(_), ProcedureEvent::Complete) => Err(ProcedureRefusal::AlreadyCompleted),
            (Some(ProcedureState::Completed), ProcedureEvent::Revise) => {
                Ok(ProcedureState::Completed)
            }
            (Some(ProcedureState::EnteredInError), ProcedureEvent::Revise) => {
                Err(ProcedureRefusal::EnteredInError)
            }
            (Some(ProcedureState::Completed), ProcedureEvent::ReviseCause) => {
                Ok(ProcedureState::Completed)
            }
            (Some(ProcedureState::EnteredInError), ProcedureEvent::ReviseCause) => {
                Err(ProcedureRefusal::EnteredInError)
            }
            (Some(ProcedureState::Completed), ProcedureEvent::EnterInError) => {
                Ok(ProcedureState::EnteredInError)
            }
            (Some(ProcedureState::EnteredInError), ProcedureEvent::EnterInError) => {
                Err(ProcedureRefusal::EnteredInError)
            }
        }
    }

    pub fn allowed_actions(
        state: Option<ProcedureState>,
        ctx: &ProcedureContext,
    ) -> Vec<ProcedureEvent> {
        ProcedureEvent::ALL
            .into_iter()
            .filter(|event| transition(state, *event, ctx).is_ok())
            .collect()
    }
}

pub mod finding_lifecycle {
    use alloc::vec::Vec;

    pub const RECORDED_STATUS: &str = "recorded";
    pub const RESOLVED_STATUS: &str = "resolved";
    pub const ENTERED_IN_ERROR_STATUS: &str = "entered_in_error";
    pub const RECORDED_EVENT: &str = "recorded";
    pub const REVISED_EVENT: &str = "revised";
    pub const RESOLVED_EVENT: &str = "resolved";
    pub const ENTERED_IN_ERROR_EVENT: &str = super::procedure_lifecycle::ENTERED_IN_ERROR_EVENT;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FindingState {
        Recorded,
        Resolved,
        EnteredInError,
    }

    impl FindingState {
        pub const RECORDED: &'static str = RECORDED_STATUS;
        pub const RESOLVED: &'static str = RESOLVED_STATUS;
        pub const ENTERED_IN_ERROR: &'static str = ENTERED_IN_ERROR_STATUS;
        pub const ALL: [FindingState; 3] = [Self::Recorded, Self::Resolved, Self::EnteredInError];

        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Recorded => RECORDED_STATUS,
                Self::Resolved => RESOLVED_STATUS,
                Self::EnteredInError => ENTERED_IN_ERROR_STATUS,
            }
        }

        pub fn parse(text: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|state| state.as_str() == text)
        }

        pub const fn counts(self) -> bool {
            !matches!(self, Self::EnteredInError)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FindingEvent {
        Record,
        Revise,
        Resolve,
        EnterInError,
    }

    impl FindingEvent {
        pub const ALL: [FindingEvent; 4] = [
            Self::Record,
            Self::Revise,
            Self::Resolve,
            Self::EnterInError,
        ];

        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Record => RECORDED_EVENT,
                Self::Revise => REVISED_EVENT,
                Self::Resolve => RESOLVED_EVENT,
                Self::EnterInError => ENTERED_IN_ERROR_EVENT,
            }
        }

        pub fn parse(text: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|event| event.as_str() == text)
        }
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct FindingContext;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FindingRefusal {
        NoFinding,
        AlreadyRecorded,
        NotRecorded,
        EnteredInError,
    }

    impl core::fmt::Display for FindingRefusal {
        fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.write_str(match self {
                Self::NoFinding => "no finding",
                Self::AlreadyRecorded => "already recorded",
                Self::NotRecorded => "not recorded",
                Self::EnteredInError => "entered in error",
            })
        }
    }

    impl core::error::Error for FindingRefusal {}

    pub fn transition(
        state: Option<FindingState>,
        event: FindingEvent,
        _ctx: &FindingContext,
    ) -> Result<FindingState, FindingRefusal> {
        match (state, event) {
            (None, FindingEvent::Record) => Ok(FindingState::Recorded),
            (None, _) => Err(FindingRefusal::NoFinding),
            (Some(_), FindingEvent::Record) => Err(FindingRefusal::AlreadyRecorded),
            (Some(FindingState::Recorded), FindingEvent::Revise) => Ok(FindingState::Recorded),
            (Some(FindingState::Resolved), FindingEvent::Revise) => Ok(FindingState::Resolved),
            (Some(FindingState::EnteredInError), FindingEvent::Revise) => {
                Err(FindingRefusal::EnteredInError)
            }
            (Some(FindingState::Recorded), FindingEvent::Resolve) => Ok(FindingState::Resolved),
            (Some(FindingState::Resolved), FindingEvent::Resolve) => {
                Err(FindingRefusal::NotRecorded)
            }
            (Some(FindingState::EnteredInError), FindingEvent::Resolve) => {
                Err(FindingRefusal::EnteredInError)
            }
            (Some(FindingState::Recorded | FindingState::Resolved), FindingEvent::EnterInError) => {
                Ok(FindingState::EnteredInError)
            }
            (Some(FindingState::EnteredInError), FindingEvent::EnterInError) => {
                Err(FindingRefusal::EnteredInError)
            }
        }
    }

    pub fn allowed_actions(state: Option<FindingState>, ctx: &FindingContext) -> Vec<FindingEvent> {
        FindingEvent::ALL
            .into_iter()
            .filter(|event| transition(state, *event, ctx).is_ok())
            .collect()
    }
}
