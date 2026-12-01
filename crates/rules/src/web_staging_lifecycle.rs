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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WebSubmissionOutcome {
    Pending,
    MatchedExisting,
    CreatedNew,
    Booked,
    Declined,
}

impl WebSubmissionOutcome {
    pub const ALL: [WebSubmissionOutcome; 5] = [
        Self::Pending,
        Self::MatchedExisting,
        Self::CreatedNew,
        Self::Booked,
        Self::Declined,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => PENDING_OUTCOME,
            Self::MatchedExisting => MATCHED_EXISTING_OUTCOME,
            Self::CreatedNew => CREATED_NEW_OUTCOME,
            Self::Booked => BOOKED_OUTCOME,
            Self::Declined => DECLINED_OUTCOME,
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            PENDING_OUTCOME => Some(Self::Pending),
            MATCHED_EXISTING_OUTCOME => Some(Self::MatchedExisting),
            CREATED_NEW_OUTCOME => Some(Self::CreatedNew),
            BOOKED_OUTCOME => Some(Self::Booked),
            DECLINED_OUTCOME => Some(Self::Declined),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WebSubmissionEvent {
    MatchExisting,
    CreatePatient,
    Book,
    Decline,
}

impl WebSubmissionEvent {
    pub const ALL: [WebSubmissionEvent; 4] = [
        Self::MatchExisting,
        Self::CreatePatient,
        Self::Book,
        Self::Decline,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MatchExisting => MATCH_EXISTING_EVENT,
            Self::CreatePatient => CREATE_PATIENT_EVENT,
            Self::Book => BOOK_EVENT,
            Self::Decline => DECLINE_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WebSubmissionAction {
    MatchExisting,
    CreatePatient,
    Decline,
}

impl WebSubmissionAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MatchExisting => MATCH_EXISTING_EVENT,
            Self::CreatePatient => CREATE_PATIENT_EVENT,
            Self::Decline => DECLINE_EVENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSubmissionRefusal {
    AlreadyProcessed,
}

impl core::fmt::Display for WebSubmissionRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::AlreadyProcessed => "web submission has already been processed",
        })
    }
}

impl core::error::Error for WebSubmissionRefusal {}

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
