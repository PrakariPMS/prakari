use alloc::vec::Vec;

pub const CREATED_EVENT: &str = "created";
pub const SUBMITTED_EVENT: &str = "submitted";
pub const ACKNOWLEDGED_EVENT: &str = "acknowledged";
pub const REJECTED_EVENT: &str = "rejected";
pub const DENIED_EVENT: &str = "denied";
pub const ADJUDICATED_EVENT: &str = "adjudicated";
pub const CLOSED_EVENT: &str = "closed";
pub const REVISED_EVENT: &str = "revised";
pub const DISCARDED_EVENT: &str = "discarded";
pub const REPLACED_EVENT: &str = "replaced";
pub const CREATED_STATUS: &str = "created";
pub const SUBMITTED_STATUS: &str = "submitted";
pub const ACKNOWLEDGED_STATUS: &str = "acknowledged";
pub const REJECTED_STATUS: &str = "rejected";
pub const DENIED_STATUS: &str = "denied";
pub const ADJUDICATED_STATUS: &str = "adjudicated";
pub const CLOSED_STATUS: &str = "closed";
pub const DISCARDED_STATUS: &str = "discarded";

closed_enum! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ClaimKind {
        #[default]
        Ffs => "ffs",
        Encounter => "encounter",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ClaimState: sql_list {
        Created => CREATED_STATUS,
        Submitted => SUBMITTED_STATUS,
        Acknowledged => ACKNOWLEDGED_STATUS,
        Rejected => REJECTED_STATUS,
        Denied => DENIED_STATUS,
        Adjudicated => ADJUDICATED_STATUS,
        Closed => CLOSED_STATUS,
        Discarded => DISCARDED_STATUS,
    }
}

impl ClaimState {
    pub fn is_active(self) -> bool {
        match self {
            Self::Created
            | Self::Submitted
            | Self::Acknowledged
            | Self::Rejected
            | Self::Denied
            | Self::Adjudicated => true,
            Self::Closed | Self::Discarded => false,
        }
    }

    pub fn is_submitted(self) -> bool {
        match self {
            Self::Submitted
            | Self::Acknowledged
            | Self::Rejected
            | Self::Denied
            | Self::Adjudicated => true,
            Self::Created | Self::Closed | Self::Discarded => false,
        }
    }

    pub fn is_draft(self) -> bool {
        match self {
            Self::Created => true,
            Self::Submitted
            | Self::Acknowledged
            | Self::Rejected
            | Self::Denied
            | Self::Adjudicated
            | Self::Closed
            | Self::Discarded => false,
        }
    }

    pub fn awaits_payer(self) -> bool {
        match self {
            Self::Submitted | Self::Acknowledged | Self::Rejected | Self::Denied => true,
            Self::Created | Self::Adjudicated | Self::Closed | Self::Discarded => false,
        }
    }

    pub fn statuses_where(predicate: fn(ClaimState) -> bool) -> Vec<&'static str> {
        Self::ALL
            .into_iter()
            .filter(|state| predicate(*state))
            .map(ClaimState::as_str)
            .collect()
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ClaimEvent {
        Created => CREATED_EVENT,
        Submitted => SUBMITTED_EVENT,
        Acknowledged => ACKNOWLEDGED_EVENT,
        Rejected => REJECTED_EVENT,
        Denied => DENIED_EVENT,
        Adjudicated => ADJUDICATED_EVENT,
        Replaced => REPLACED_EVENT,
        Closed => CLOSED_EVENT,
        Revised => REVISED_EVENT,
        Discarded => DISCARDED_EVENT,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaimContext {
    pub linked: bool,
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ClaimRefusal: error {
        NoClaim => "no claim",
        AlreadyCreated => "claim already created",
        AlreadySubmitted => "claim already submitted",
        NotSubmitted => "claim not submitted",
        AlreadyAdjudicated => "claim already adjudicated",
        AlreadyRejected => "claim already rejected",
        AlreadyDenied => "claim already denied",
        NotRefused => "claim not refused by the payer",
        LinkedClaim => "claim is linked to another claim",
        AlreadyClosed => "claim already closed",
        AlreadyDiscarded => "claim already discarded",
    }
}

pub fn transition(
    state: Option<ClaimState>,
    event: ClaimEvent,
    ctx: &ClaimContext,
) -> Result<ClaimState, ClaimRefusal> {
    use ClaimEvent as Event;
    use ClaimState as State;
    match (state, event) {
        (None, Event::Created) => Ok(State::Created),
        (None, _) => Err(ClaimRefusal::NoClaim),
        (Some(_), Event::Created) => Err(ClaimRefusal::AlreadyCreated),
        (Some(State::Discarded), _) => Err(ClaimRefusal::AlreadyDiscarded),
        (Some(State::Closed), Event::Acknowledged) => Ok(State::Closed),
        (Some(State::Closed), Event::Revised | Event::Submitted) => {
            Err(ClaimRefusal::AlreadySubmitted)
        }
        (Some(State::Closed), _) => Err(ClaimRefusal::AlreadyClosed),
        (Some(State::Created), Event::Revised) => Ok(State::Created),
        (Some(State::Created), Event::Submitted) => Ok(State::Submitted),
        (
            Some(State::Created),
            Event::Acknowledged | Event::Rejected | Event::Denied | Event::Adjudicated,
        ) => Err(ClaimRefusal::NotSubmitted),
        (Some(State::Created), Event::Replaced) => Err(ClaimRefusal::NotRefused),
        (Some(State::Created), Event::Closed) if ctx.linked => Ok(State::Closed),
        (Some(State::Created), Event::Closed) => Err(ClaimRefusal::NotSubmitted),
        (Some(State::Created), Event::Discarded) if ctx.linked => Err(ClaimRefusal::LinkedClaim),
        (Some(State::Created), Event::Discarded) => Ok(State::Discarded),
        (Some(_), Event::Revised | Event::Submitted | Event::Discarded) => {
            Err(ClaimRefusal::AlreadySubmitted)
        }
        (Some(State::Submitted), Event::Acknowledged) => Ok(State::Acknowledged),
        (Some(state), Event::Acknowledged) => Ok(state),
        (Some(State::Submitted | State::Acknowledged), Event::Rejected) => Ok(State::Rejected),
        (Some(State::Submitted | State::Acknowledged), Event::Denied) => Ok(State::Denied),
        (Some(State::Submitted | State::Acknowledged | State::Denied), Event::Adjudicated) => {
            Ok(State::Adjudicated)
        }
        (Some(State::Adjudicated), Event::Adjudicated) => Ok(State::Adjudicated),
        (Some(State::Submitted | State::Acknowledged), Event::Replaced) => {
            Err(ClaimRefusal::NotRefused)
        }
        (Some(State::Rejected | State::Denied), Event::Replaced) => Ok(State::Closed),
        (Some(State::Rejected), Event::Rejected | Event::Denied | Event::Adjudicated) => {
            Err(ClaimRefusal::AlreadyRejected)
        }
        (Some(State::Denied), Event::Rejected | Event::Denied) => Err(ClaimRefusal::AlreadyDenied),
        (Some(State::Adjudicated), Event::Rejected | Event::Denied | Event::Replaced) => {
            Err(ClaimRefusal::AlreadyAdjudicated)
        }
        (
            Some(
                State::Submitted
                | State::Acknowledged
                | State::Rejected
                | State::Denied
                | State::Adjudicated,
            ),
            Event::Closed,
        ) => Ok(State::Closed),
    }
}

pub fn allowed_actions(state: Option<ClaimState>, ctx: &ClaimContext) -> Vec<ClaimEvent> {
    ClaimEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event, ctx).is_ok())
        .collect()
}
