pub mod exam_lifecycle {
    use alloc::string::String;
    use alloc::vec::Vec;

    use crate::sql_names::sql_names;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExamState {
        Absent,
        Recorded,
        Finished,
        EnteredInError,
    }

    impl ExamState {
        pub const RECORDED: &'static str = "recorded";
        pub const FINISHED: &'static str = "finished";
        pub const ENTERED_IN_ERROR: &'static str = "entered_in_error";
        pub const ALL: [ExamState; 4] = [
            ExamState::Absent,
            ExamState::Recorded,
            ExamState::Finished,
            ExamState::EnteredInError,
        ];

        pub const fn as_stored(self) -> Option<&'static str> {
            match self {
                ExamState::Absent => None,
                ExamState::Recorded => Some(Self::RECORDED),
                ExamState::Finished => Some(Self::FINISHED),
                ExamState::EnteredInError => Some(Self::ENTERED_IN_ERROR),
            }
        }

        pub const fn counts(self) -> bool {
            match self {
                ExamState::Recorded | ExamState::Finished => true,
                ExamState::Absent | ExamState::EnteredInError => false,
            }
        }

        pub fn sql_list(predicate: fn(ExamState) -> bool) -> String {
            sql_names(&Self::ALL, predicate, |state| {
                state.as_stored().unwrap_or_default()
            })
        }

        pub fn parse(text: &str) -> Option<Self> {
            match text {
                Self::RECORDED => Some(Self::Recorded),
                Self::FINISHED => Some(Self::Finished),
                Self::ENTERED_IN_ERROR => Some(Self::EnteredInError),
                _ => None,
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExamEvent {
        Record,
        AddReadings,
        Revise,
        UndoReadings,
        EnterInError,
        UndoRecording,
        Stage,
        Finish,
        CarryForward,
        RecordBoneLoss,
        RecordSurfaceRecession,
    }

    impl ExamEvent {
        pub const RECORDED: &'static str = "recorded";
        pub const READINGS_ADDED: &'static str = "readings_added";
        pub const REVISED: &'static str = "revised";
        pub const READINGS_UNDONE: &'static str = "readings_undone";
        pub const ENTERED_IN_ERROR: &'static str = "entered_in_error";
        pub const STAGED: &'static str = "staged";
        pub const FINISHED: &'static str = "finished";
        pub const CARRIED_FORWARD: &'static str = "carried_forward";
        pub const BONE_LOSS_RECORDED: &'static str = "bone_loss_recorded";
        pub const SURFACE_RECESSION_RECORDED: &'static str = "surface_recession_recorded";
        pub const ALL: [ExamEvent; 11] = [
            ExamEvent::Record,
            ExamEvent::AddReadings,
            ExamEvent::Revise,
            ExamEvent::UndoReadings,
            ExamEvent::EnterInError,
            ExamEvent::UndoRecording,
            ExamEvent::Stage,
            ExamEvent::Finish,
            ExamEvent::CarryForward,
            ExamEvent::RecordBoneLoss,
            ExamEvent::RecordSurfaceRecession,
        ];

        pub const fn as_str(self) -> &'static str {
            match self {
                ExamEvent::Record => Self::RECORDED,
                ExamEvent::AddReadings => Self::READINGS_ADDED,
                ExamEvent::Revise => Self::REVISED,
                ExamEvent::UndoReadings => Self::READINGS_UNDONE,
                ExamEvent::EnterInError | ExamEvent::UndoRecording => Self::ENTERED_IN_ERROR,
                ExamEvent::Stage => Self::STAGED,
                ExamEvent::Finish => Self::FINISHED,
                ExamEvent::CarryForward => Self::CARRIED_FORWARD,
                ExamEvent::RecordBoneLoss => Self::BONE_LOSS_RECORDED,
                ExamEvent::RecordSurfaceRecession => Self::SURFACE_RECESSION_RECORDED,
            }
        }

        pub fn parse_stream(text: &str) -> Option<Self> {
            match text {
                Self::RECORDED => Some(Self::Record),
                Self::READINGS_ADDED => Some(Self::AddReadings),
                Self::REVISED => Some(Self::Revise),
                Self::READINGS_UNDONE => Some(Self::UndoReadings),
                Self::ENTERED_IN_ERROR => Some(Self::EnterInError),
                Self::STAGED => Some(Self::Stage),
                Self::FINISHED => Some(Self::Finish),
                Self::CARRIED_FORWARD => Some(Self::CarryForward),
                Self::BONE_LOSS_RECORDED => Some(Self::RecordBoneLoss),
                Self::SURFACE_RECESSION_RECORDED => Some(Self::RecordSurfaceRecession),
                _ => None,
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ExamContext {
        pub readings_still_stand: bool,
        pub revision_stands: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExamRefusal {
        AbsentExam,
        AlreadyRecorded,
        ExamFinished,
        AlreadyFinished,
        EnteredInError,
        LaterEventStillCounts,
    }

    impl core::fmt::Display for ExamRefusal {
        fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.write_str(match self {
                Self::AbsentExam => "no perio exam",
                Self::AlreadyRecorded => "already recorded",
                Self::ExamFinished => "exam finished",
                Self::AlreadyFinished => "already finished",
                Self::EnteredInError => "entered in error",
                Self::LaterEventStillCounts => "a later event still counts",
            })
        }
    }

    impl core::error::Error for ExamRefusal {}

    pub fn transition(
        state: ExamState,
        event: ExamEvent,
        ctx: ExamContext,
    ) -> Result<ExamState, ExamRefusal> {
        match (state, event) {
            (ExamState::Absent, ExamEvent::Record | ExamEvent::CarryForward) => {
                Ok(ExamState::Recorded)
            }
            (ExamState::Absent, _) => Err(ExamRefusal::AbsentExam),
            (ExamState::Recorded, ExamEvent::Record | ExamEvent::CarryForward) => {
                Err(ExamRefusal::AlreadyRecorded)
            }
            (
                ExamState::Recorded,
                ExamEvent::AddReadings
                | ExamEvent::Revise
                | ExamEvent::UndoReadings
                | ExamEvent::Stage
                | ExamEvent::RecordBoneLoss
                | ExamEvent::RecordSurfaceRecession,
            ) => Ok(ExamState::Recorded),
            (ExamState::Recorded, ExamEvent::Finish) => Ok(ExamState::Finished),
            (ExamState::Recorded, ExamEvent::EnterInError) => Ok(ExamState::EnteredInError),
            (ExamState::Recorded, ExamEvent::UndoRecording) => {
                if ctx.readings_still_stand || ctx.revision_stands {
                    Err(ExamRefusal::LaterEventStillCounts)
                } else {
                    Ok(ExamState::EnteredInError)
                }
            }
            (ExamState::Finished, ExamEvent::Record | ExamEvent::CarryForward) => {
                Err(ExamRefusal::AlreadyRecorded)
            }
            (
                ExamState::Finished,
                ExamEvent::AddReadings
                | ExamEvent::UndoReadings
                | ExamEvent::RecordSurfaceRecession,
            ) => Err(ExamRefusal::ExamFinished),
            (
                ExamState::Finished,
                ExamEvent::Revise | ExamEvent::Stage | ExamEvent::RecordBoneLoss,
            ) => Ok(ExamState::Finished),
            (ExamState::Finished, ExamEvent::EnterInError) => Ok(ExamState::EnteredInError),
            (ExamState::Finished, ExamEvent::UndoRecording) => {
                Err(ExamRefusal::LaterEventStillCounts)
            }
            (ExamState::Finished, ExamEvent::Finish) => Err(ExamRefusal::AlreadyFinished),
            (ExamState::EnteredInError, ExamEvent::UndoRecording) => {
                Err(ExamRefusal::LaterEventStillCounts)
            }
            (ExamState::EnteredInError, _) => Err(ExamRefusal::EnteredInError),
        }
    }

    pub fn allowed_actions(state: ExamState, ctx: ExamContext) -> Vec<ExamEvent> {
        ExamEvent::ALL
            .into_iter()
            .filter(|event| transition(state, *event, ctx).is_ok())
            .collect()
    }
}

pub mod readings_lifecycle {
    use alloc::vec::Vec;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReadingsState {
        Absent,
        Added,
        Undone,
    }

    impl ReadingsState {
        pub const ADDED: &'static str = "added";
        pub const UNDONE: &'static str = "undone";
        pub const ALL: [ReadingsState; 3] = [
            ReadingsState::Absent,
            ReadingsState::Added,
            ReadingsState::Undone,
        ];

        pub const fn as_stored(self) -> Option<&'static str> {
            match self {
                ReadingsState::Absent => None,
                ReadingsState::Added => Some(Self::ADDED),
                ReadingsState::Undone => Some(Self::UNDONE),
            }
        }

        pub fn parse(text: &str) -> Option<Self> {
            match text {
                Self::ADDED => Some(Self::Added),
                Self::UNDONE => Some(Self::Undone),
                _ => None,
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReadingsEvent {
        Add,
        Undo,
    }

    impl ReadingsEvent {
        pub const ALL: [ReadingsEvent; 2] = [ReadingsEvent::Add, ReadingsEvent::Undo];
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReadingsRefusal {
        NotAdded,
        AlreadyAdded,
        AlreadyUndone,
    }

    impl core::fmt::Display for ReadingsRefusal {
        fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.write_str(match self {
                Self::NotAdded => "readings not added",
                Self::AlreadyAdded => "readings already added",
                Self::AlreadyUndone => "readings already undone",
            })
        }
    }

    impl core::error::Error for ReadingsRefusal {}

    pub fn transition(
        state: ReadingsState,
        event: ReadingsEvent,
    ) -> Result<ReadingsState, ReadingsRefusal> {
        match (state, event) {
            (ReadingsState::Absent, ReadingsEvent::Add) => Ok(ReadingsState::Added),
            (ReadingsState::Absent, ReadingsEvent::Undo) => Err(ReadingsRefusal::NotAdded),
            (ReadingsState::Added, ReadingsEvent::Add) => Err(ReadingsRefusal::AlreadyAdded),
            (ReadingsState::Added, ReadingsEvent::Undo) => Ok(ReadingsState::Undone),
            (ReadingsState::Undone, _) => Err(ReadingsRefusal::AlreadyUndone),
        }
    }

    pub fn allowed_actions(state: ReadingsState) -> Vec<ReadingsEvent> {
        ReadingsEvent::ALL
            .into_iter()
            .filter(|event| transition(state, *event).is_ok())
            .collect()
    }
}
