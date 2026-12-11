use alloc::vec::Vec;

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReviewOutcome {
        Reviewed => "reviewed",
        Flagged => "flagged",
    }
}

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReviewState {
        Unreviewed => "unreviewed",
        Reviewed => "reviewed",
        Flagged => "flagged",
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

closed_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReviewRefusal: error {
        OwnUse => "own use",
        AlreadyReviewed => "already reviewed",
        NotReviewed => "not reviewed",
        NotTheReviewer => "not the reviewer",
        ReviewNotToday => "review not today",
    }
}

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
