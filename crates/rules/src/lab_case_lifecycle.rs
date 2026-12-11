use alloc::vec::Vec;

pub const SENT_EVENT: &str = "sent";
pub const ACKNOWLEDGED_EVENT: &str = "acknowledged";
pub const SHIPPED_EVENT: &str = "shipped";
pub const RECEIVED_EVENT: &str = "received";
pub const SENT_STAGE: &str = "sent";
pub const AT_LAB_STAGE: &str = "at_lab";
pub const SHIPPED_STAGE: &str = "shipped";
pub const RECEIVED_STAGE: &str = "received";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum LabCaseState {
        Sent => SENT_STAGE,
        AtLab => AT_LAB_STAGE,
        Shipped => SHIPPED_STAGE,
        Received => RECEIVED_STAGE,
    }
}

impl LabCaseState {
    pub fn is_out(self) -> bool {
        self != Self::Received
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum LabCaseEvent {
        Send => SENT_EVENT,
        Acknowledge => ACKNOWLEDGED_EVENT,
        Ship => SHIPPED_EVENT,
        Receive => RECEIVED_EVENT,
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

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LabCaseRefusal: error {
        NoLabCase => "no lab case",
        LabCaseAlreadyOut => "lab case already out",
        LabCaseAlreadyBack => "lab case already back",
        LabCaseAlreadyReached => "lab case already reached that stage",
        VisitNotSeat => "visit is not the seat appointment for this lab case",
        VisitNotLinked => "visit is not linked to this lab case",
    }
}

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
