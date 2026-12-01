use alloc::string::String;
use alloc::vec::Vec;

use crate::sql_names::sql_names;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanItemState {
    Proposed,
    Accepted,
    Declined,
}

impl PlanItemState {
    pub const ALL: [Self; 3] = [Self::Proposed, Self::Accepted, Self::Declined];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Accepted => "accepted",
            Self::Declined => "declined",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanItemEvent {
    Accept,
    Decline,
    Complete,
}

impl PlanItemEvent {
    pub const ALL: [Self; 3] = [Self::Accept, Self::Decline, Self::Complete];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
            Self::Complete => "complete",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanItemAction {
    Accept,
    Decline,
    Complete,
    Refer,
    Unrefer,
}

impl PlanItemAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
            Self::Complete => "complete",
            Self::Refer => "refer",
            Self::Unrefer => "unrefer",
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanVersionState {
    Current,
    Superseded,
    Dropped,
}

impl PlanVersionState {
    pub const ALL: [Self; 3] = [Self::Current, Self::Superseded, Self::Dropped];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Superseded => "superseded",
            Self::Dropped => "dropped",
        }
    }

    pub const fn is_current(self) -> bool {
        match self {
            Self::Current => true,
            Self::Superseded | Self::Dropped => false,
        }
    }

    pub fn sql_list(predicate: fn(Self) -> bool) -> String {
        sql_names(&Self::ALL, predicate, Self::as_str)
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanVersionEvent {
    Supersede,
    Restore,
    Undo,
}

impl PlanVersionEvent {
    pub const ALL: [Self; 3] = [Self::Supersede, Self::Restore, Self::Undo];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanVersionContext {
    pub later_event_counts: bool,
}

pub const QUIET_VERSION: PlanVersionContext = PlanVersionContext {
    later_event_counts: false,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanRefusal {
    ItemNotAcceptable,
    ItemNotDeclinable,
    VersionSuperseded,
    ItemAlreadyCompleted,
    VersionNotSupersedable,
    VersionNotRestorable,
    VersionNotUndoable,
}

impl PlanRefusal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ItemNotAcceptable => "plan item is not acceptable",
            Self::ItemNotDeclinable => "plan item is not declinable",
            Self::VersionSuperseded => "plan version is superseded",
            Self::ItemAlreadyCompleted => "plan item already has a live procedure",
            Self::VersionNotSupersedable => "plan version cannot be superseded",
            Self::VersionNotRestorable => "plan version cannot be restored",
            Self::VersionNotUndoable => "plan version cannot be undone",
        }
    }
}

impl core::fmt::Display for PlanRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl core::error::Error for PlanRefusal {}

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
