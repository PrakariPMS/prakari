use alloc::string::String;
use alloc::vec::Vec;

use crate::sql_names::sql_names;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaimKind {
    #[default]
    Ffs,
    Encounter,
}

impl ClaimKind {
    pub const ALL: [ClaimKind; 2] = [Self::Ffs, Self::Encounter];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ffs => "ffs",
            Self::Encounter => "encounter",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "ffs" => Some(Self::Ffs),
            "encounter" => Some(Self::Encounter),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaimState {
    Created,
    Submitted,
    Acknowledged,
    Rejected,
    Denied,
    Adjudicated,
    Closed,
    Discarded,
}

impl ClaimState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => CREATED_STATUS,
            Self::Submitted => SUBMITTED_STATUS,
            Self::Acknowledged => ACKNOWLEDGED_STATUS,
            Self::Rejected => REJECTED_STATUS,
            Self::Denied => DENIED_STATUS,
            Self::Adjudicated => ADJUDICATED_STATUS,
            Self::Closed => CLOSED_STATUS,
            Self::Discarded => DISCARDED_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            CREATED_STATUS => Some(Self::Created),
            SUBMITTED_STATUS => Some(Self::Submitted),
            ACKNOWLEDGED_STATUS => Some(Self::Acknowledged),
            REJECTED_STATUS => Some(Self::Rejected),
            DENIED_STATUS => Some(Self::Denied),
            ADJUDICATED_STATUS => Some(Self::Adjudicated),
            CLOSED_STATUS => Some(Self::Closed),
            DISCARDED_STATUS => Some(Self::Discarded),
            _ => None,
        }
    }

    pub const ALL: [ClaimState; 8] = [
        Self::Created,
        Self::Submitted,
        Self::Acknowledged,
        Self::Rejected,
        Self::Denied,
        Self::Adjudicated,
        Self::Closed,
        Self::Discarded,
    ];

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

    pub fn sql_list(predicate: fn(ClaimState) -> bool) -> String {
        sql_names(&Self::ALL, predicate, ClaimState::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaimEvent {
    Created,
    Submitted,
    Acknowledged,
    Rejected,
    Denied,
    Adjudicated,
    Replaced,
    Closed,
    Revised,
    Discarded,
}

impl ClaimEvent {
    pub const ALL: [ClaimEvent; 10] = [
        Self::Created,
        Self::Submitted,
        Self::Acknowledged,
        Self::Rejected,
        Self::Denied,
        Self::Adjudicated,
        Self::Replaced,
        Self::Closed,
        Self::Revised,
        Self::Discarded,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => CREATED_EVENT,
            Self::Submitted => SUBMITTED_EVENT,
            Self::Acknowledged => ACKNOWLEDGED_EVENT,
            Self::Rejected => REJECTED_EVENT,
            Self::Denied => DENIED_EVENT,
            Self::Adjudicated => ADJUDICATED_EVENT,
            Self::Replaced => REPLACED_EVENT,
            Self::Closed => CLOSED_EVENT,
            Self::Revised => REVISED_EVENT,
            Self::Discarded => DISCARDED_EVENT,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == stored)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaimContext {
    pub linked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimRefusal {
    NoClaim,
    AlreadyCreated,
    AlreadySubmitted,
    NotSubmitted,
    AlreadyAdjudicated,
    AlreadyRejected,
    AlreadyDenied,
    NotRefused,
    LinkedClaim,
    AlreadyClosed,
    AlreadyDiscarded,
}

impl core::fmt::Display for ClaimRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::NoClaim => "no claim",
            Self::AlreadyCreated => "claim already created",
            Self::AlreadySubmitted => "claim already submitted",
            Self::NotSubmitted => "claim not submitted",
            Self::AlreadyAdjudicated => "claim already adjudicated",
            Self::AlreadyRejected => "claim already rejected",
            Self::AlreadyDenied => "claim already denied",
            Self::NotRefused => "claim not refused by the payer",
            Self::LinkedClaim => "claim is linked to another claim",
            Self::AlreadyClosed => "claim already closed",
            Self::AlreadyDiscarded => "claim already discarded",
        })
    }
}

impl core::error::Error for ClaimRefusal {}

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
