use alloc::vec::Vec;

pub const SENT_STATUS: &str = "sent";
pub const SCHEDULED_STATUS: &str = "scheduled";
pub const COMPLETED_STATUS: &str = "completed";
pub const LOST_STATUS: &str = "lost";

pub const SCHEDULE_EVENT: &str = "schedule";
pub const COMPLETE_EVENT: &str = "complete";
pub const MARK_LOST_EVENT: &str = "mark_lost";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ReferralState: sql_list {
        Sent => SENT_STATUS,
        Scheduled => SCHEDULED_STATUS,
        Completed => COMPLETED_STATUS,
        Lost => LOST_STATUS,
    }
}

impl ReferralState {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Sent | Self::Scheduled)
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ReferralEvent {
        Schedule => SCHEDULE_EVENT,
        Complete => COMPLETE_EVENT,
        MarkLost => MARK_LOST_EVENT,
    }
}

pub type ReferralAction = ReferralEvent;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReferralRefusal: error {
        AlreadyScheduled => "referral is already scheduled",
        AlreadyCompleted => "referral is already completed",
        AlreadyLost => "referral is already marked lost",
    }
}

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
        .collect()
}
