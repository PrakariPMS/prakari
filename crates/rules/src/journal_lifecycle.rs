use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    Standing,
    Reversed,
    Reversal,
}

impl EntryState {
    pub const STANDING_NAME: &str = "standing";
    pub const REVERSED_NAME: &str = "reversed";
    pub const REVERSAL_NAME: &str = "reversal";
    pub const ALL: [EntryState; 3] = [
        EntryState::Standing,
        EntryState::Reversed,
        EntryState::Reversal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EntryState::Standing => Self::STANDING_NAME,
            EntryState::Reversed => Self::REVERSED_NAME,
            EntryState::Reversal => Self::REVERSAL_NAME,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            Self::STANDING_NAME => Some(Self::Standing),
            Self::REVERSED_NAME => Some(Self::Reversed),
            Self::REVERSAL_NAME => Some(Self::Reversal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryEvent {
    Post,
    Reverse,
}

impl EntryEvent {
    pub const ALL: [EntryEvent; 2] = [EntryEvent::Post, EntryEvent::Reverse];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryCtx {
    pub reverses: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryRefusal {
    NotPosted,
    AlreadyPosted,
    AlreadyReversed,
    ReversalIsTerminal,
}

impl core::fmt::Display for EntryRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::NotPosted => "entry not posted",
            Self::AlreadyPosted => "entry already posted",
            Self::AlreadyReversed => "entry already reversed",
            Self::ReversalIsTerminal => "a reversal cannot be reversed",
        })
    }
}

impl core::error::Error for EntryRefusal {}

pub fn transition(
    state: Option<EntryState>,
    event: EntryEvent,
    ctx: EntryCtx,
) -> Result<EntryState, EntryRefusal> {
    match (state, event, ctx.reverses) {
        (None, EntryEvent::Post, false) => Ok(EntryState::Standing),
        (None, EntryEvent::Post, true) => Ok(EntryState::Reversal),
        (None, EntryEvent::Reverse, _) => Err(EntryRefusal::NotPosted),
        (Some(EntryState::Standing), EntryEvent::Post, _) => Err(EntryRefusal::AlreadyPosted),
        (Some(EntryState::Standing), EntryEvent::Reverse, _) => Ok(EntryState::Reversed),
        (Some(EntryState::Reversed), EntryEvent::Post, _) => Err(EntryRefusal::AlreadyPosted),
        (Some(EntryState::Reversed), EntryEvent::Reverse, _) => Err(EntryRefusal::AlreadyReversed),
        (Some(EntryState::Reversal), EntryEvent::Post, _) => Err(EntryRefusal::AlreadyPosted),
        (Some(EntryState::Reversal), EntryEvent::Reverse, _) => {
            Err(EntryRefusal::ReversalIsTerminal)
        }
    }
}

pub fn allowed_actions(state: Option<EntryState>, ctx: EntryCtx) -> Vec<EntryEvent> {
    EntryEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event, ctx).is_ok())
        .collect()
}
