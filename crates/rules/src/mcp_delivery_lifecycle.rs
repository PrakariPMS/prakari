use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum McpDeliveryState {
    Pending,
    Delivered,
    Failed,
    DeadLetter,
}

impl McpDeliveryState {
    pub const ALL: [Self; 4] = [
        Self::Pending,
        Self::Delivered,
        Self::Failed,
        Self::DeadLetter,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
            Self::DeadLetter => "dead_letter",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum McpDeliveryEvent {
    Succeed,
    RetryLater,
    Exhaust,
}

impl McpDeliveryEvent {
    pub const ALL: [Self; 3] = [Self::Succeed, Self::RetryLater, Self::Exhaust];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum McpDeliveryAction {
    Succeed,
    RetryLater,
    Exhaust,
}

impl McpDeliveryAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeed => "succeed",
            Self::RetryLater => "retry_later",
            Self::Exhaust => "exhaust",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpDeliveryRefusal {
    AlreadyDelivered,
    AlreadyDeadLettered,
}

pub fn transition(
    state: McpDeliveryState,
    event: McpDeliveryEvent,
) -> Result<McpDeliveryState, McpDeliveryRefusal> {
    match (state, event) {
        (McpDeliveryState::Pending | McpDeliveryState::Failed, McpDeliveryEvent::Succeed) => {
            Ok(McpDeliveryState::Delivered)
        }
        (McpDeliveryState::Pending | McpDeliveryState::Failed, McpDeliveryEvent::RetryLater) => {
            Ok(McpDeliveryState::Failed)
        }
        (McpDeliveryState::Pending | McpDeliveryState::Failed, McpDeliveryEvent::Exhaust) => {
            Ok(McpDeliveryState::DeadLetter)
        }
        (McpDeliveryState::Delivered, _) => Err(McpDeliveryRefusal::AlreadyDelivered),
        (McpDeliveryState::DeadLetter, _) => Err(McpDeliveryRefusal::AlreadyDeadLettered),
    }
}

pub fn allowed_actions(state: McpDeliveryState) -> Vec<McpDeliveryAction> {
    let mut actions = Vec::new();
    for event in McpDeliveryEvent::ALL {
        if transition(state, event).is_ok() {
            actions.push(match event {
                McpDeliveryEvent::Succeed => McpDeliveryAction::Succeed,
                McpDeliveryEvent::RetryLater => McpDeliveryAction::RetryLater,
                McpDeliveryEvent::Exhaust => McpDeliveryAction::Exhaust,
            });
        }
    }
    actions
}
