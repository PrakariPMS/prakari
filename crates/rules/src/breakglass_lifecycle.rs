use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOutcome {
    Reviewed,
    Flagged,
}

impl ReviewOutcome {
    pub const ALL: [ReviewOutcome; 2] = [ReviewOutcome::Reviewed, ReviewOutcome::Flagged];

    pub fn as_str(self) -> &'static str {
        match self {
            ReviewOutcome::Reviewed => "reviewed",
            ReviewOutcome::Flagged => "flagged",
        }
    }

    pub fn parse(text: &str) -> Option<ReviewOutcome> {
        ReviewOutcome::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    Unreviewed,
    Reviewed,
    Flagged,
}

impl ReviewState {
    pub const ALL: [ReviewState; 3] = [
        ReviewState::Unreviewed,
        ReviewState::Reviewed,
        ReviewState::Flagged,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReviewState::Unreviewed => "unreviewed",
            ReviewState::Reviewed => "reviewed",
            ReviewState::Flagged => "flagged",
        }
    }

    pub fn parse(text: &str) -> Option<ReviewState> {
        ReviewState::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewEvent {
    Review(ReviewOutcome),
    Undo,
}

impl ReviewEvent {
    pub const ALL: [ReviewEvent; 3] = [
        ReviewEvent::Review(ReviewOutcome::Reviewed),
        ReviewEvent::Review(ReviewOutcome::Flagged),
        ReviewEvent::Undo,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewCtx {
    pub actor_is_subject: bool,
    pub actor_is_reviewer: bool,
    pub on_review_day: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewRefusal {
    OwnUse,
    AlreadyReviewed,
    NotReviewed,
    NotTheReviewer,
    ReviewNotToday,
}

impl core::fmt::Display for ReviewRefusal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::OwnUse => "own use",
            Self::AlreadyReviewed => "already reviewed",
            Self::NotReviewed => "not reviewed",
            Self::NotTheReviewer => "not the reviewer",
            Self::ReviewNotToday => "review not today",
        })
    }
}

impl core::error::Error for ReviewRefusal {}

pub fn transition(
    state: ReviewState,
    event: ReviewEvent,
    ctx: &ReviewCtx,
) -> Result<ReviewState, ReviewRefusal> {
    match event {
        ReviewEvent::Review(_) if ctx.actor_is_subject => Err(ReviewRefusal::OwnUse),
        ReviewEvent::Review(_) if state != ReviewState::Unreviewed => {
            Err(ReviewRefusal::AlreadyReviewed)
        }
        ReviewEvent::Review(ReviewOutcome::Reviewed) => Ok(ReviewState::Reviewed),
        ReviewEvent::Review(ReviewOutcome::Flagged) => Ok(ReviewState::Flagged),
        ReviewEvent::Undo if state == ReviewState::Unreviewed => Err(ReviewRefusal::NotReviewed),
        ReviewEvent::Undo if !ctx.actor_is_reviewer => Err(ReviewRefusal::NotTheReviewer),
        ReviewEvent::Undo if !ctx.on_review_day => Err(ReviewRefusal::ReviewNotToday),
        ReviewEvent::Undo => Ok(ReviewState::Unreviewed),
    }
}

pub fn allowed_actions(state: ReviewState, ctx: &ReviewCtx) -> Vec<ReviewEvent> {
    ReviewEvent::ALL
        .into_iter()
        .filter(|event| transition(state, *event, ctx).is_ok())
        .collect()
}

pub fn replay(events: &[ReviewEvent]) -> Result<ReviewState, ReviewRefusal> {
    let accepting = ReviewCtx {
        actor_is_subject: false,
        actor_is_reviewer: true,
        on_review_day: true,
    };
    let mut state = ReviewState::Unreviewed;
    for event in events {
        state = transition(state, *event, &accepting)?;
    }
    Ok(state)
}
