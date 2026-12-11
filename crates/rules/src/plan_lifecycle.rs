use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanItemState {
        Proposed => "proposed",
        Accepted => "accepted",
        Declined => "declined",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanItemEvent {
        Accept => "accept",
        Decline => "decline",
        Complete => "complete",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanItemAction {
        Accept => "accept",
        Decline => "decline",
        Complete => "complete",
        Refer => "refer",
        Unrefer => "unrefer",
    }
}

impl PlanItemAction {
    fn from_event(event: PlanItemEvent) -> Self {
        match event {
            PlanItemEvent::Accept => Self::Accept,
            PlanItemEvent::Decline => Self::Decline,
            PlanItemEvent::Complete => Self::Complete,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanItemContext {
    pub version_current: bool,
    pub live_procedure_linked: bool,
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanVersionState: sql_list {
        Current => "current",
        Superseded => "superseded",
        Dropped => "dropped",
    }
}

impl PlanVersionState {
    pub const fn is_current(self) -> bool {
        match self {
            Self::Current => true,
            Self::Superseded | Self::Dropped => false,
        }
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanVersionEvent {
        Supersede,
        Restore,
        Undo,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanVersionContext {
    pub later_event_counts: bool,
}

pub const QUIET_VERSION: PlanVersionContext = PlanVersionContext {
    later_event_counts: false,
};

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlanRefusal: as_str, error {
        ItemNotAcceptable => "plan item is not acceptable",
        ItemNotDeclinable => "plan item is not declinable",
        VersionSuperseded => "plan version is superseded",
        ItemAlreadyCompleted => "plan item already has a live procedure",
        VersionNotSupersedable => "plan version cannot be superseded",
        VersionNotRestorable => "plan version cannot be restored",
        VersionNotUndoable => "plan version cannot be undone",
    }
}

pub fn transition(
    state: PlanItemState,
    event: PlanItemEvent,
    ctx: &PlanItemContext,
) -> Result<PlanItemState, PlanRefusal> {
    match (state, event) {
        (state, PlanItemEvent::Complete) if !ctx.live_procedure_linked => Ok(state),
        (_, PlanItemEvent::Complete) => Err(PlanRefusal::ItemAlreadyCompleted),
        _ if !ctx.version_current => Err(PlanRefusal::VersionSuperseded),
        (_, PlanItemEvent::Accept | PlanItemEvent::Decline) if ctx.live_procedure_linked => {
            Err(PlanRefusal::ItemAlreadyCompleted)
        }
        (PlanItemState::Proposed | PlanItemState::Declined, PlanItemEvent::Accept) => {
            Ok(PlanItemState::Accepted)
        }
        (PlanItemState::Accepted, PlanItemEvent::Accept) => Err(PlanRefusal::ItemNotAcceptable),
        (PlanItemState::Proposed, PlanItemEvent::Decline) => Ok(PlanItemState::Declined),
        (PlanItemState::Accepted, PlanItemEvent::Decline) => Ok(PlanItemState::Declined),
        (PlanItemState::Declined, PlanItemEvent::Decline) => Err(PlanRefusal::ItemNotDeclinable),
    }
}

pub fn referral_guard(ctx: &PlanItemContext) -> Result<(), PlanRefusal> {
    if ctx.live_procedure_linked {
        Err(PlanRefusal::ItemAlreadyCompleted)
    } else {
        Ok(())
    }
}

pub fn allowed_actions(
    state: PlanItemState,
    ctx: &PlanItemContext,
    referred: bool,
) -> Vec<PlanItemAction> {
    let mut actions = PlanItemEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event, ctx).is_ok())
        .map(PlanItemAction::from_event)
        .collect::<Vec<_>>();
    if referral_guard(ctx).is_ok() {
        actions.push(if referred {
            PlanItemAction::Unrefer
        } else {
            PlanItemAction::Refer
        });
    }
    actions
}

pub fn transition_version(
    state: PlanVersionState,
    event: PlanVersionEvent,
    ctx: PlanVersionContext,
) -> Result<PlanVersionState, PlanRefusal> {
    match (state, event) {
        (PlanVersionState::Current, PlanVersionEvent::Supersede) => {
            Ok(PlanVersionState::Superseded)
        }
        (PlanVersionState::Superseded | PlanVersionState::Dropped, PlanVersionEvent::Supersede) => {
            Err(PlanRefusal::VersionNotSupersedable)
        }
        (PlanVersionState::Superseded, PlanVersionEvent::Restore) => Ok(PlanVersionState::Current),
        (PlanVersionState::Current | PlanVersionState::Dropped, PlanVersionEvent::Restore) => {
            Err(PlanRefusal::VersionNotRestorable)
        }
        (PlanVersionState::Current, PlanVersionEvent::Undo) if !ctx.later_event_counts => {
            Ok(PlanVersionState::Dropped)
        }
        (_, PlanVersionEvent::Undo) => Err(PlanRefusal::VersionNotUndoable),
    }
}

pub fn allowed_version_actions(
    state: PlanVersionState,
    ctx: PlanVersionContext,
) -> Vec<PlanVersionEvent> {
    PlanVersionEvent::ALL
        .into_iter()
        .filter(|event| transition_version(state, *event, ctx).is_ok())
        .collect()
}
