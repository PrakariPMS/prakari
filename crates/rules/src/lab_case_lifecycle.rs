use alloc::vec::Vec;

pub const SENT_EVENT: &str = "sent";
pub const ACKNOWLEDGED_EVENT: &str = "acknowledged";
pub const SHIPPED_EVENT: &str = "shipped";
pub const RECEIVED_EVENT: &str = "received";
pub const SENT_STAGE: &str = "sent";
pub const AT_LAB_STAGE: &str = "at_lab";
pub const SHIPPED_STAGE: &str = "shipped";
pub const RECEIVED_STAGE: &str = "received";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabCaseState {
    Sent,
    AtLab,
    Shipped,
    Received,
}

impl LabCaseState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sent => SENT_STAGE,
            Self::AtLab => AT_LAB_STAGE,
            Self::Shipped => SHIPPED_STAGE,
            Self::Received => RECEIVED_STAGE,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            SENT_STAGE => Some(Self::Sent),
            AT_LAB_STAGE => Some(Self::AtLab),
            SHIPPED_STAGE => Some(Self::Shipped),
            RECEIVED_STAGE => Some(Self::Received),
            _ => None,
        }
    }

    pub fn is_out(self) -> bool {
        self != Self::Received
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabCaseEvent {
    Send,
    Acknowledge,
    Ship,
    Receive,
}

impl LabCaseEvent {
    pub const ALL: [LabCaseEvent; 4] = [Self::Send, Self::Acknowledge, Self::Ship, Self::Receive];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Send => SENT_EVENT,
            Self::Acknowledge => ACKNOWLEDGED_EVENT,
            Self::Ship => SHIPPED_EVENT,
            Self::Receive => RECEIVED_EVENT,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|event| event.as_str() == stored)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabCaseAction {
    Send,
    Acknowledge,
    Ship,
    Receive,
    Invoice,
    LinkVisit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VisitLabAction {
    TryIn,
    RecordContact,
}

impl LabCaseAction {
    fn from_event(event: LabCaseEvent) -> Self {
        match event {
            LabCaseEvent::Send => Self::Send,
            LabCaseEvent::Acknowledge => Self::Acknowledge,
            LabCaseEvent::Ship => Self::Ship,
            LabCaseEvent::Receive => Self::Receive,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabCaseRefusal {
    NoLabCase,
    LabCaseAlreadyOut,
    LabCaseAlreadyBack,
    LabCaseAlreadyReached,
    VisitNotSeat,
    VisitNotLinked,
}

impl core::fmt::Display for LabCaseRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::NoLabCase => "no lab case",
            Self::LabCaseAlreadyOut => "lab case already out",
            Self::LabCaseAlreadyBack => "lab case already back",
            Self::LabCaseAlreadyReached => "lab case already reached that stage",
            Self::VisitNotSeat => "visit is not the seat appointment for this lab case",
            Self::VisitNotLinked => "visit is not linked to this lab case",
        })
    }
}

impl core::error::Error for LabCaseRefusal {}

pub fn transition(
    state: Option<LabCaseState>,
    event: LabCaseEvent,
) -> Result<LabCaseState, LabCaseRefusal> {
    use LabCaseEvent::{Acknowledge, Receive, Send, Ship};
    use LabCaseState::{AtLab, Received, Sent, Shipped};
    match (state, event) {
        (None, Send) | (Some(Received), Send) => Ok(Sent),
        (None, _) => Err(LabCaseRefusal::NoLabCase),
        (Some(_), Send) => Err(LabCaseRefusal::LabCaseAlreadyOut),
        (Some(Received), _) => Err(LabCaseRefusal::LabCaseAlreadyBack),
        (Some(Sent), Acknowledge) => Ok(AtLab),
        (Some(Sent | AtLab), Ship) => Ok(Shipped),
        (Some(_), Receive) => Ok(Received),
        (Some(_), Acknowledge | Ship) => Err(LabCaseRefusal::LabCaseAlreadyReached),
    }
}

pub fn invoice_guard(state: Option<LabCaseState>) -> Result<(), LabCaseRefusal> {
    if state.is_some() {
        Ok(())
    } else {
        Err(LabCaseRefusal::NoLabCase)
    }
}

pub fn link_visit_guard(state: Option<LabCaseState>) -> Result<(), LabCaseRefusal> {
    if state.is_some() {
        Ok(())
    } else {
        Err(LabCaseRefusal::NoLabCase)
    }
}

pub fn try_in_guard(
    state: Option<LabCaseState>,
    is_seat_visit: bool,
) -> Result<(), LabCaseRefusal> {
    match (state, is_seat_visit) {
        (None, _) => Err(LabCaseRefusal::NoLabCase),
        (Some(LabCaseState::Received), _) => Err(LabCaseRefusal::LabCaseAlreadyBack),
        (Some(_), false) => Err(LabCaseRefusal::VisitNotSeat),
        (Some(_), true) => Ok(()),
    }
}

pub fn patient_contact_guard(
    state: Option<LabCaseState>,
    is_linked_visit: bool,
) -> Result<(), LabCaseRefusal> {
    match (state, is_linked_visit) {
        (None, _) => Err(LabCaseRefusal::NoLabCase),
        (Some(LabCaseState::Received), _) => Err(LabCaseRefusal::LabCaseAlreadyBack),
        (Some(_), false) => Err(LabCaseRefusal::VisitNotLinked),
        (Some(_), true) => Ok(()),
    }
}

pub fn visit_lab_actions(
    state: LabCaseState,
    is_seat_visit: bool,
    is_linked_visit: bool,
) -> Vec<VisitLabAction> {
    let mut actions = Vec::new();
    if try_in_guard(Some(state), is_seat_visit).is_ok() {
        actions.push(VisitLabAction::TryIn);
    }
    if patient_contact_guard(Some(state), is_linked_visit).is_ok() {
        actions.push(VisitLabAction::RecordContact);
    }
    actions
}

pub fn allowed_actions(state: LabCaseState) -> Vec<LabCaseAction> {
    let mut actions: Vec<LabCaseAction> = LabCaseEvent::ALL
        .into_iter()
        .filter(|event| transition(Some(state), *event).is_ok())
        .map(LabCaseAction::from_event)
        .collect();
    if invoice_guard(Some(state)).is_ok() {
        actions.push(LabCaseAction::Invoice);
    }
    if link_visit_guard(Some(state)).is_ok() {
        actions.push(LabCaseAction::LinkVisit);
    }
    actions
}
