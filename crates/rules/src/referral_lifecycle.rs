use alloc::string::String;
use alloc::vec::Vec;

use crate::sql_names::sql_names;

pub const SENT_STATUS: &str = "sent";
pub const SCHEDULED_STATUS: &str = "scheduled";
pub const COMPLETED_STATUS: &str = "completed";
pub const LOST_STATUS: &str = "lost";

pub const SCHEDULE_EVENT: &str = "schedule";
pub const COMPLETE_EVENT: &str = "complete";
pub const MARK_LOST_EVENT: &str = "mark_lost";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferralState {
    Sent,
    Scheduled,
    Completed,
    Lost,
}

impl ReferralState {
    pub const ALL: [ReferralState; 4] = [Self::Sent, Self::Scheduled, Self::Completed, Self::Lost];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sent => SENT_STATUS,
            Self::Scheduled => SCHEDULED_STATUS,
            Self::Completed => COMPLETED_STATUS,
            Self::Lost => LOST_STATUS,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            SENT_STATUS => Some(Self::Sent),
            SCHEDULED_STATUS => Some(Self::Scheduled),
            COMPLETED_STATUS => Some(Self::Completed),
            LOST_STATUS => Some(Self::Lost),
            _ => None,
        }
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Sent | Self::Scheduled)
    }

    pub fn sql_list(predicate: fn(Self) -> bool) -> String {
        sql_names(&Self::ALL, predicate, Self::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferralEvent {
    Schedule,
    Complete,
    MarkLost,
}

impl ReferralEvent {
    pub const ALL: [ReferralEvent; 3] = [Self::Schedule, Self::Complete, Self::MarkLost];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => SCHEDULE_EVENT,
            Self::Complete => COMPLETE_EVENT,
            Self::MarkLost => MARK_LOST_EVENT,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == stored)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferralAction {
    Schedule,
    Complete,
    MarkLost,
}

impl ReferralAction {
    fn from_event(event: ReferralEvent) -> Self {
        match event {
            ReferralEvent::Schedule => Self::Schedule,
            ReferralEvent::Complete => Self::Complete,
            ReferralEvent::MarkLost => Self::MarkLost,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferralRefusal {
    AlreadyScheduled,
    AlreadyCompleted,
    AlreadyLost,
}

impl core::fmt::Display for ReferralRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::AlreadyScheduled => "referral is already scheduled",
            Self::AlreadyCompleted => "referral is already completed",
            Self::AlreadyLost => "referral is already marked lost",
        })
    }
}

impl core::error::Error for ReferralRefusal {}

pub fn transition(
    state: ReferralState,
    event: ReferralEvent,
) -> Result<ReferralState, ReferralRefusal> {
    use ReferralEvent::{Complete, MarkLost, Schedule};
    use ReferralState::{Completed, Lost, Scheduled, Sent};
    match (state, event) {
        (Sent, Schedule) => Ok(Scheduled),
        (Scheduled, Schedule) => Err(ReferralRefusal::AlreadyScheduled),
        (Sent | Scheduled, Complete) => Ok(Completed),
        (Sent | Scheduled, MarkLost) => Ok(Lost),
        (Completed, _) => Err(ReferralRefusal::AlreadyCompleted),
        (Lost, _) => Err(ReferralRefusal::AlreadyLost),
    }
}

pub fn allowed_actions(state: ReferralState) -> Vec<ReferralAction> {
    ReferralEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event).is_ok())
        .map(ReferralAction::from_event)
        .collect()
}
