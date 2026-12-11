closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DeliveryState {
        Pending => "pending",
        Sent => "sent",
        Failed => "failed",
        Unknown => "unknown",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryEvent {
    SentOk,
    FailedDefinitely,
    TimedOut,
    ConfirmedSent,
    ConfirmedNotSent,
    RetryDue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryRefusal;

impl core::fmt::Display for DeliveryRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("delivery event not allowed in this state")
    }
}

impl core::error::Error for DeliveryRefusal {}

pub fn transition(
    state: DeliveryState,
    event: DeliveryEvent,
) -> Result<DeliveryState, DeliveryRefusal> {
    use DeliveryEvent::*;
    use DeliveryState::*;
    match (state, event) {
        (Pending, SentOk) => Ok(Sent),
        (Pending, FailedDefinitely) => Ok(Failed),
        (Pending, TimedOut) => Ok(Unknown),
        (Unknown, ConfirmedSent) => Ok(Sent),
        (Unknown, ConfirmedNotSent) | (Failed, RetryDue) => Ok(Pending),
        _ => Err(DeliveryRefusal),
    }
}
