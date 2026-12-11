use alloc::vec::Vec;

pub const PENDING_OUTCOME: &str = "pending";
pub const MATCHED_EXISTING_OUTCOME: &str = "matched_existing";
pub const CREATED_NEW_OUTCOME: &str = "created_new";
pub const BOOKED_OUTCOME: &str = "booked";
pub const DECLINED_OUTCOME: &str = "declined";

pub const MATCH_EXISTING_EVENT: &str = "match_existing";
pub const CREATE_PATIENT_EVENT: &str = "create_patient";
pub const BOOK_EVENT: &str = "book";
pub const DECLINE_EVENT: &str = "decline";

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WebSubmissionOutcome {
        Pending => PENDING_OUTCOME,
        MatchedExisting => MATCHED_EXISTING_OUTCOME,
        CreatedNew => CREATED_NEW_OUTCOME,
        Booked => BOOKED_OUTCOME,
        Declined => DECLINED_OUTCOME,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WebSubmissionEvent {
        MatchExisting => MATCH_EXISTING_EVENT,
        CreatePatient => CREATE_PATIENT_EVENT,
        Book => BOOK_EVENT,
        Decline => DECLINE_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum WebSubmissionAction {
        MatchExisting => MATCH_EXISTING_EVENT,
        CreatePatient => CREATE_PATIENT_EVENT,
        Decline => DECLINE_EVENT,
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WebSubmissionRefusal: error {
        AlreadyProcessed => "web submission has already been processed",
    }
}

pub fn transition(
    state: WebSubmissionOutcome,
    event: WebSubmissionEvent,
) -> Result<WebSubmissionOutcome, WebSubmissionRefusal> {
    use WebSubmissionEvent::{Book, CreatePatient, Decline, MatchExisting};
    use WebSubmissionOutcome::{Booked, CreatedNew, Declined, MatchedExisting, Pending};
    match (state, event) {
        (Pending, MatchExisting) => Ok(MatchedExisting),
        (Pending, CreatePatient) => Ok(CreatedNew),
        (Pending, Book) => Ok(Booked),
        (Pending, Decline) => Ok(Declined),
        (MatchedExisting | CreatedNew | Booked | Declined, _) => {
            Err(WebSubmissionRefusal::AlreadyProcessed)
        }
    }
}

pub fn allowed_actions(state: WebSubmissionOutcome) -> Vec<WebSubmissionAction> {
    match state {
        WebSubmissionOutcome::Pending => alloc::vec![
            WebSubmissionAction::MatchExisting,
            WebSubmissionAction::CreatePatient,
            WebSubmissionAction::Decline,
        ],
        WebSubmissionOutcome::MatchedExisting
        | WebSubmissionOutcome::CreatedNew
        | WebSubmissionOutcome::Booked
        | WebSubmissionOutcome::Declined => Vec::new(),
    }
}
