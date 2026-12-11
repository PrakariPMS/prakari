use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum EntryState {
        Standing => Self::STANDING_NAME,
        Reversed => Self::REVERSED_NAME,
        Reversal => Self::REVERSAL_NAME,
    }
}

impl EntryState {
    pub const STANDING_NAME: &str = "standing";
    pub const REVERSED_NAME: &str = "reversed";
    pub const REVERSAL_NAME: &str = "reversal";
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum EntryEvent {
        Post,
        Reverse,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryCtx {
    pub reverses: bool,
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum EntryRefusal: error {
        NotPosted => "entry not posted",
        AlreadyPosted => "entry already posted",
        AlreadyReversed => "entry already reversed",
        ReversalIsTerminal => "a reversal cannot be reversed",
    }
}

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
