use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum McpDeliveryState {
        Pending => "pending",
        Delivered => "delivered",
        Failed => "failed",
        DeadLetter => "dead_letter",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum McpDeliveryEvent {
        Succeed => "succeed",
        RetryLater => "retry_later",
        Exhaust => "exhaust",
    }
}

pub type McpDeliveryAction = McpDeliveryEvent;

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
    McpDeliveryEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event).is_ok())
        .collect()
}
