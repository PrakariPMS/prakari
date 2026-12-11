pub mod procedure_lifecycle {
    use alloc::string::String;
    use alloc::vec::Vec;

    pub const COMPLETED_STATUS: &str = "completed";
    pub const ENTERED_IN_ERROR_STATUS: &str = "entered_in_error";
    pub const COMPLETED_EVENT: &str = "completed";
    pub const REVISED_EVENT: &str = "revised";
    pub const CAUSE_REVISED_EVENT: &str = "cause_revised";
    pub const ENTERED_IN_ERROR_EVENT: &str = "entered_in_error";

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ProcedureState: sql_list {
            Completed => COMPLETED_STATUS,
            EnteredInError => ENTERED_IN_ERROR_STATUS,
        }
    }

    impl ProcedureState {
        pub const COMPLETED: &'static str = COMPLETED_STATUS;
        pub const ENTERED_IN_ERROR: &'static str = ENTERED_IN_ERROR_STATUS;

        pub const fn counts(self) -> bool {
            match self {
                Self::Completed => true,
                Self::EnteredInError => false,
            }
        }

        pub fn sql_voided() -> String {
            Self::sql_list(|state| !state.counts())
        }
    }

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ProcedureEvent {
            Complete => COMPLETED_EVENT,
            Revise => REVISED_EVENT,
            ReviseCause => CAUSE_REVISED_EVENT,
            EnterInError => ENTERED_IN_ERROR_EVENT,
        }
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct ProcedureContext;

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ProcedureRefusal: error {
            NoProcedure => "no procedure",
            AlreadyCompleted => "already completed",
            EnteredInError => "entered in error",
        }
    }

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

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum FindingState {
            Recorded => RECORDED_STATUS,
            Resolved => RESOLVED_STATUS,
            EnteredInError => ENTERED_IN_ERROR_STATUS,
        }
    }

    impl FindingState {
        pub const RECORDED: &'static str = RECORDED_STATUS;
        pub const RESOLVED: &'static str = RESOLVED_STATUS;
        pub const ENTERED_IN_ERROR: &'static str = ENTERED_IN_ERROR_STATUS;

        pub const fn counts(self) -> bool {
            !matches!(self, Self::EnteredInError)
        }
    }

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum FindingEvent {
            Record => RECORDED_EVENT,
            Revise => REVISED_EVENT,
            Resolve => RESOLVED_EVENT,
            EnterInError => ENTERED_IN_ERROR_EVENT,
        }
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct FindingContext;

    closed_enum! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum FindingRefusal: error {
            NoFinding => "no finding",
            AlreadyRecorded => "already recorded",
            NotRecorded => "not recorded",
            EnteredInError => "entered in error",
        }
    }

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
