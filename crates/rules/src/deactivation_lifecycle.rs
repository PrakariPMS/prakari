use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeactivationState {
    Active,
    Deactivated,
}

impl DeactivationState {
    pub const ALL: [DeactivationState; 2] =
        [DeactivationState::Active, DeactivationState::Deactivated];

    pub fn as_str(self) -> &'static str {
        match self {
            DeactivationState::Active => "active",
            DeactivationState::Deactivated => "deactivated",
        }
    }

    pub fn parse(text: &str) -> Option<DeactivationState> {
        DeactivationState::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeactivationEvent {
    Deactivate,
    Undo,
    Reactivate,
}

impl DeactivationEvent {
    pub const ALL: [DeactivationEvent; 3] = [
        DeactivationEvent::Deactivate,
        DeactivationEvent::Undo,
        DeactivationEvent::Reactivate,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeactivationCtx {
    pub actor_is_deactivator: bool,
    pub on_deactivation_practice_day: bool,
}

impl DeactivationCtx {
    pub const IGNORED: Self = Self {
        actor_is_deactivator: false,
        on_deactivation_practice_day: false,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeactivationRefusal {
    AlreadyDeactivated,
    NotDeactivated,
    NotTheDeactivator,
    DeactivationNotToday,
}

impl core::fmt::Display for DeactivationRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::AlreadyDeactivated => "already deactivated",
            Self::NotDeactivated => "not deactivated",
            Self::NotTheDeactivator => "not the deactivator",
            Self::DeactivationNotToday => "deactivation not today",
        })
    }
}

impl core::error::Error for DeactivationRefusal {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeactivationClosure {
    Undo,
    Reactivate,
}

impl DeactivationClosure {
    pub fn as_str(self) -> &'static str {
        match self {
            DeactivationClosure::Undo => "undo",
            DeactivationClosure::Reactivate => "reactivate",
        }
    }

    pub fn parse(text: &str) -> Option<DeactivationClosure> {
        match text {
            "undo" => Some(DeactivationClosure::Undo),
            "reactivate" => Some(DeactivationClosure::Reactivate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeactivationEpisode {
    pub closure: Option<DeactivationClosure>,
}

pub fn transition(
    state: DeactivationState,
    event: DeactivationEvent,
    ctx: &DeactivationCtx,
) -> Result<DeactivationState, DeactivationRefusal> {
    match (state, event) {
        (DeactivationState::Active, DeactivationEvent::Deactivate) => {
            Ok(DeactivationState::Deactivated)
        }
        (DeactivationState::Active, DeactivationEvent::Undo | DeactivationEvent::Reactivate) => {
            Err(DeactivationRefusal::NotDeactivated)
        }
        (DeactivationState::Deactivated, DeactivationEvent::Deactivate) => {
            Err(DeactivationRefusal::AlreadyDeactivated)
        }
        (DeactivationState::Deactivated, DeactivationEvent::Reactivate) => {
            Ok(DeactivationState::Active)
        }
        (DeactivationState::Deactivated, DeactivationEvent::Undo) if !ctx.actor_is_deactivator => {
            Err(DeactivationRefusal::NotTheDeactivator)
        }
        (DeactivationState::Deactivated, DeactivationEvent::Undo)
            if !ctx.on_deactivation_practice_day =>
        {
            Err(DeactivationRefusal::DeactivationNotToday)
        }
        (DeactivationState::Deactivated, DeactivationEvent::Undo) => Ok(DeactivationState::Active),
    }
}

pub fn allowed_actions(state: DeactivationState, ctx: &DeactivationCtx) -> Vec<DeactivationEvent> {
    DeactivationEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event, ctx).is_ok())
        .collect()
}

pub fn replay(events: &[DeactivationEvent]) -> Result<DeactivationState, DeactivationRefusal> {
    let accepting = DeactivationCtx {
        actor_is_deactivator: true,
        on_deactivation_practice_day: true,
    };
    let mut state = DeactivationState::Active;
    for event in events {
        state = transition(state, *event, &accepting)?;
    }
    Ok(state)
}

pub fn events_of(episodes: &[DeactivationEpisode]) -> Vec<DeactivationEvent> {
    let mut events = Vec::new();
    for episode in episodes {
        events.push(DeactivationEvent::Deactivate);
        let Some(closure) = episode.closure else {
            continue;
        };
        events.push(match closure {
            DeactivationClosure::Undo => DeactivationEvent::Undo,
            DeactivationClosure::Reactivate => DeactivationEvent::Reactivate,
        });
    }
    events
}
