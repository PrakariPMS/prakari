use crate::sql_names::sql_names;
use alloc::string::String;
use alloc::vec::Vec;
use chrono::{Duration, NaiveDate, NaiveDateTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppointmentStatus {
    Scheduled,
    Completed,
    Cancelled,
    NoShow,
}

impl AppointmentStatus {
    pub const ALL: [AppointmentStatus; 4] = [
        AppointmentStatus::Scheduled,
        AppointmentStatus::Completed,
        AppointmentStatus::Cancelled,
        AppointmentStatus::NoShow,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            AppointmentStatus::Scheduled => "scheduled",
            AppointmentStatus::Completed => "completed",
            AppointmentStatus::Cancelled => "cancelled",
            AppointmentStatus::NoShow => "no-show",
        }
    }

    pub const fn is_still_to_attend(self) -> bool {
        match self {
            AppointmentStatus::Scheduled => true,
            AppointmentStatus::Completed
            | AppointmentStatus::Cancelled
            | AppointmentStatus::NoShow => false,
        }
    }

    pub fn sql_list(predicate: fn(AppointmentStatus) -> bool) -> String {
        sql_names(&Self::ALL, predicate, AppointmentStatus::as_str)
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        match text {
            "scheduled" => Some(AppointmentStatus::Scheduled),
            "completed" => Some(AppointmentStatus::Completed),
            "cancelled" => Some(AppointmentStatus::Cancelled),
            "no-show" => Some(AppointmentStatus::NoShow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppointmentConfirmation {
    Unconfirmed,
    LeftMessage,
    Confirmed,
}

impl AppointmentConfirmation {
    pub const fn as_str(self) -> &'static str {
        match self {
            AppointmentConfirmation::Unconfirmed => "unconfirmed",
            AppointmentConfirmation::LeftMessage => "left message",
            AppointmentConfirmation::Confirmed => "confirmed",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        match text {
            "unconfirmed" => Some(AppointmentConfirmation::Unconfirmed),
            "left message" => Some(AppointmentConfirmation::LeftMessage),
            "confirmed" => Some(AppointmentConfirmation::Confirmed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitFlow {
    Arrived,
    Seated,
    CheckedOut,
}

impl VisitFlow {
    pub const fn as_str(self) -> &'static str {
        match self {
            VisitFlow::Arrived => "arrived",
            VisitFlow::Seated => "seated",
            VisitFlow::CheckedOut => "checked out",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        match text {
            "arrived" => Some(VisitFlow::Arrived),
            "seated" => Some(VisitFlow::Seated),
            "checked out" => Some(VisitFlow::CheckedOut),
            _ => None,
        }
    }
}

pub const FLOW_NONE: &str = "none";

pub fn flow_column(flow: Option<VisitFlow>) -> &'static str {
    match flow {
        None => FLOW_NONE,
        Some(step) => step.as_str(),
    }
}

pub fn parse_flow_column(text: &str) -> Option<Option<VisitFlow>> {
    if text == FLOW_NONE {
        Some(None)
    } else {
        VisitFlow::from_stored(text).map(Some)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisitState {
    pub status: AppointmentStatus,
    pub flow: Option<VisitFlow>,
    pub confirmation: AppointmentConfirmation,
}

impl VisitState {
    pub const fn initial() -> Self {
        Self {
            status: AppointmentStatus::Scheduled,
            flow: None,
            confirmation: AppointmentConfirmation::Unconfirmed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitAction {
    Book,
    Confirm,
    LeftMessage,
    Unconfirm,
    Arrive,
    Seat,
    CheckOut,
    NoShow,
    Cancel,
    Reschedule,
    Complete,
    Rebook,
    UndoBooking,
}

impl VisitAction {
    pub const ALL: [VisitAction; 12] = [
        VisitAction::Book,
        VisitAction::Confirm,
        VisitAction::LeftMessage,
        VisitAction::Unconfirm,
        VisitAction::Arrive,
        VisitAction::Seat,
        VisitAction::CheckOut,
        VisitAction::NoShow,
        VisitAction::Cancel,
        VisitAction::Reschedule,
        VisitAction::Complete,
        VisitAction::Rebook,
    ];

    pub const fn event_type(self) -> Option<&'static str> {
        match self {
            VisitAction::Book => Some("booked"),
            VisitAction::Confirm => Some("confirmed"),
            VisitAction::LeftMessage => Some("left message"),
            VisitAction::Unconfirm => Some("unconfirmed"),
            VisitAction::Arrive => Some("arrived"),
            VisitAction::Seat => Some("seated"),
            VisitAction::CheckOut => Some("checked out"),
            VisitAction::NoShow => Some("no-show"),
            VisitAction::Cancel => Some("cancelled"),
            VisitAction::Reschedule => Some("rescheduled"),
            VisitAction::Complete => Some("completed"),
            VisitAction::Rebook | VisitAction::UndoBooking => None,
        }
    }

    pub const fn stored_event(self) -> &'static str {
        match self.event_type() {
            Some(name) => name,
            None => panic!("visit action is not a stored event"),
        }
    }

    pub fn from_event(event_type: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|action| action.event_type() == Some(event_type))
    }
}

pub fn visit_days(
    starts_local: NaiveDateTime,
    ends_local: NaiveDateTime,
) -> (NaiveDate, NaiveDate) {
    let last_minute = (ends_local - Duration::seconds(1)).max(starts_local);
    (starts_local.date(), last_minute.date())
}

pub fn covers_day(starts_local: NaiveDateTime, ends_local: NaiveDateTime, day: NaiveDate) -> bool {
    let (first, last) = visit_days(starts_local, ends_local);
    first <= day && day <= last
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisitCtx {
    pub is_today: bool,
    pub completed_by_import: bool,
    pub existing: bool,
    pub already_replaced: bool,
    pub has_visit_type: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisitRefusal {
    VisitAlreadyBooked,
    AppointmentNotScheduled,
    AppointmentNotToday,
    FlowStepAlreadyRecorded,
    FlowOutOfOrder,
    AppointmentCompleted,
    AppointmentAlreadyClosed,
    NoShowAfterVisitStarted,
    CancelAfterCheckOut,
    AlreadyReplaced,
    NoVisitType,
    NoVisitTypeToReschedule,
}

pub fn transition(
    state: VisitState,
    action: VisitAction,
    ctx: VisitCtx,
) -> Result<VisitState, VisitRefusal> {
    match action {
        VisitAction::Book => book(state, ctx),
        VisitAction::Confirm => set_confirmation(state, AppointmentConfirmation::Confirmed),
        VisitAction::LeftMessage => set_confirmation(state, AppointmentConfirmation::LeftMessage),
        VisitAction::Unconfirm => set_confirmation(state, AppointmentConfirmation::Unconfirmed),
        VisitAction::Arrive => advance_flow(state, VisitFlow::Arrived, ctx),
        VisitAction::Seat => advance_flow(state, VisitFlow::Seated, ctx),
        VisitAction::CheckOut => advance_flow(state, VisitFlow::CheckedOut, ctx),
        VisitAction::NoShow => mark_no_show(state, ctx),
        VisitAction::Cancel => cancel(state),
        VisitAction::Reschedule => reschedule(state, ctx),
        VisitAction::Complete => complete(state, ctx),
        VisitAction::Rebook => rebook(state, ctx),
        VisitAction::UndoBooking => cancel(state),
    }
}

pub fn allowed_actions(state: VisitState, ctx: VisitCtx) -> Vec<VisitAction> {
    VisitAction::ALL
        .into_iter()
        .filter(|action| transition(state, *action, ctx).is_ok())
        .collect()
}

fn book(state: VisitState, ctx: VisitCtx) -> Result<VisitState, VisitRefusal> {
    if ctx.existing || state != VisitState::initial() {
        Err(VisitRefusal::VisitAlreadyBooked)
    } else {
        Ok(state)
    }
}

fn set_confirmation(
    state: VisitState,
    confirmation: AppointmentConfirmation,
) -> Result<VisitState, VisitRefusal> {
    refuse_closed(state.status)?;
    if state.confirmation == AppointmentConfirmation::Confirmed
        && matches!(
            confirmation,
            AppointmentConfirmation::Confirmed | AppointmentConfirmation::LeftMessage
        )
    {
        return Err(VisitRefusal::FlowStepAlreadyRecorded);
    }
    Ok(VisitState {
        confirmation,
        ..state
    })
}

fn advance_flow(
    state: VisitState,
    step: VisitFlow,
    ctx: VisitCtx,
) -> Result<VisitState, VisitRefusal> {
    let checked_out =
        state.status == AppointmentStatus::Completed && state.flow == Some(VisitFlow::CheckedOut);
    if state.status != AppointmentStatus::Scheduled && !checked_out {
        return Err(VisitRefusal::AppointmentNotScheduled);
    }
    if !ctx.is_today {
        return Err(VisitRefusal::AppointmentNotToday);
    }
    if state.flow == Some(step) {
        return Err(VisitRefusal::FlowStepAlreadyRecorded);
    }
    let later = match step {
        VisitFlow::Arrived => {
            matches!(state.flow, Some(VisitFlow::Seated | VisitFlow::CheckedOut))
        }
        VisitFlow::Seated => state.flow == Some(VisitFlow::CheckedOut),
        VisitFlow::CheckedOut => false,
    };
    if later {
        return Err(VisitRefusal::FlowOutOfOrder);
    }
    let status = if step == VisitFlow::CheckedOut {
        AppointmentStatus::Completed
    } else {
        state.status
    };
    Ok(VisitState {
        status,
        flow: Some(step),
        ..state
    })
}

fn mark_no_show(state: VisitState, ctx: VisitCtx) -> Result<VisitState, VisitRefusal> {
    refuse_closed(state.status)?;
    if state.flow.is_some() {
        return Err(VisitRefusal::NoShowAfterVisitStarted);
    }
    if state.status == AppointmentStatus::Completed {
        return Err(VisitRefusal::AppointmentCompleted);
    }
    if !ctx.is_today {
        return Err(VisitRefusal::AppointmentNotToday);
    }
    Ok(VisitState {
        status: AppointmentStatus::NoShow,
        ..state
    })
}

fn cancel(state: VisitState) -> Result<VisitState, VisitRefusal> {
    refuse_closed(state.status)?;
    if state.flow == Some(VisitFlow::CheckedOut) {
        return Err(VisitRefusal::CancelAfterCheckOut);
    }
    if state.status == AppointmentStatus::Completed {
        return Err(VisitRefusal::AppointmentCompleted);
    }
    Ok(VisitState {
        status: AppointmentStatus::Cancelled,
        ..state
    })
}

fn reschedule(state: VisitState, ctx: VisitCtx) -> Result<VisitState, VisitRefusal> {
    if !ctx.has_visit_type {
        return Err(VisitRefusal::NoVisitTypeToReschedule);
    }
    if state.status != AppointmentStatus::Scheduled {
        return Err(VisitRefusal::AppointmentNotScheduled);
    }
    Ok(state)
}

fn rebook(state: VisitState, ctx: VisitCtx) -> Result<VisitState, VisitRefusal> {
    if ctx.already_replaced {
        return Err(VisitRefusal::AlreadyReplaced);
    }
    if !ctx.has_visit_type {
        return Err(VisitRefusal::NoVisitType);
    }
    match state.status {
        AppointmentStatus::Cancelled | AppointmentStatus::NoShow => Ok(state),
        AppointmentStatus::Completed | AppointmentStatus::Scheduled => cancel(state),
    }
}

fn complete(state: VisitState, ctx: VisitCtx) -> Result<VisitState, VisitRefusal> {
    refuse_closed(state.status)?;
    if state.status == AppointmentStatus::Completed {
        return Err(VisitRefusal::AppointmentCompleted);
    }
    if !ctx.completed_by_import {
        return Err(VisitRefusal::AppointmentNotScheduled);
    }
    Ok(VisitState {
        status: AppointmentStatus::Completed,
        ..state
    })
}

fn refuse_closed(status: AppointmentStatus) -> Result<(), VisitRefusal> {
    match status {
        AppointmentStatus::Cancelled | AppointmentStatus::NoShow => {
            Err(VisitRefusal::AppointmentAlreadyClosed)
        }
        AppointmentStatus::Scheduled | AppointmentStatus::Completed => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppointmentConfirmation, AppointmentStatus, VisitAction, VisitCtx, VisitFlow, VisitRefusal,
        VisitState, allowed_actions, covers_day, transition, visit_days,
    };
    use chrono::{NaiveDate, NaiveDateTime};

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    fn covered_days(starts: &str, ends: &str) -> Vec<NaiveDate> {
        (4..=9)
            .map(|day| date(&format!("2027-05-{day:02}")))
            .filter(|day| covers_day(at(starts), at(ends), *day))
            .collect()
    }

    #[test]
    fn a_visit_within_one_day_covers_only_that_day() {
        assert_eq!(
            covered_days("2027-05-06T09:15:00", "2027-05-06T10:05:00"),
            [date("2027-05-06")]
        );
    }

    #[test]
    fn a_visit_ending_exactly_at_midnight_covers_only_its_start_day() {
        assert_eq!(
            covered_days("2027-05-06T23:55:00", "2027-05-07T00:00:00"),
            [date("2027-05-06")]
        );
    }

    #[test]
    fn a_visit_ending_ten_minutes_past_midnight_covers_both_days() {
        assert_eq!(
            covered_days("2027-05-06T23:40:00", "2027-05-07T00:10:00"),
            [date("2027-05-06"), date("2027-05-07")]
        );
    }

    #[test]
    fn a_visit_ending_one_second_past_midnight_covers_the_next_day() {
        assert_eq!(
            covered_days("2027-05-06T23:40:00", "2027-05-07T00:00:01"),
            [date("2027-05-06"), date("2027-05-07")]
        );
    }

    #[test]
    fn a_multi_day_visit_covers_every_day_from_its_start_to_its_last_minute() {
        assert_eq!(
            covered_days("2027-05-05T22:00:00", "2027-05-08T01:00:00"),
            [
                date("2027-05-05"),
                date("2027-05-06"),
                date("2027-05-07"),
                date("2027-05-08")
            ]
        );
    }

    #[test]
    fn a_visit_of_no_length_covers_its_start_day() {
        assert_eq!(
            covered_days("2027-05-06T00:00:00", "2027-05-06T00:00:00"),
            [date("2027-05-06")]
        );
        assert_eq!(
            covered_days("2027-05-06T14:00:00", "2027-05-06T14:00:00"),
            [date("2027-05-06")]
        );
    }

    #[test]
    fn the_days_a_visit_spans_run_from_the_start_date_to_the_date_of_its_last_minute() {
        assert_eq!(
            visit_days(at("2027-05-06T23:40:00"), at("2027-05-07T00:10:00")),
            (date("2027-05-06"), date("2027-05-07"))
        );
        assert_eq!(
            visit_days(at("2027-05-06T23:55:00"), at("2027-05-07T00:00:00")),
            (date("2027-05-06"), date("2027-05-06"))
        );
    }

    const STATUSES: [AppointmentStatus; 4] = [
        AppointmentStatus::Scheduled,
        AppointmentStatus::Completed,
        AppointmentStatus::Cancelled,
        AppointmentStatus::NoShow,
    ];
    const FLOWS: [Option<VisitFlow>; 4] = [
        None,
        Some(VisitFlow::Arrived),
        Some(VisitFlow::Seated),
        Some(VisitFlow::CheckedOut),
    ];
    const CONFIRMATIONS: [AppointmentConfirmation; 3] = [
        AppointmentConfirmation::Unconfirmed,
        AppointmentConfirmation::LeftMessage,
        AppointmentConfirmation::Confirmed,
    ];
    fn contexts() -> Vec<VisitCtx> {
        let mut contexts = Vec::new();
        for is_today in [false, true] {
            for completed_by_import in [false, true] {
                for existing in [false, true] {
                    for already_replaced in [false, true] {
                        for has_visit_type in [false, true] {
                            contexts.push(VisitCtx {
                                is_today,
                                completed_by_import,
                                existing,
                                already_replaced,
                                has_visit_type,
                            });
                        }
                    }
                }
            }
        }
        contexts
    }

    #[test]
    fn an_action_is_allowed_exactly_when_the_transition_succeeds() {
        for status in STATUSES {
            for flow in FLOWS {
                for confirmation in CONFIRMATIONS {
                    let state = VisitState {
                        status,
                        flow,
                        confirmation,
                    };
                    for ctx in contexts() {
                        let allowed = allowed_actions(state, ctx);
                        for action in VisitAction::ALL {
                            assert_eq!(
                                allowed.contains(&action),
                                transition(state, action, ctx).is_ok(),
                                "{state:?} {action:?} {ctx:?}"
                            );
                        }
                        assert!(
                            !allowed.contains(&VisitAction::UndoBooking),
                            "{state:?} {ctx:?}"
                        );
                        if confirmation == AppointmentConfirmation::Confirmed {
                            assert!(
                                !allowed.contains(&VisitAction::Confirm),
                                "{state:?} {ctx:?}"
                            );
                            assert!(
                                !allowed.contains(&VisitAction::LeftMessage),
                                "{state:?} {ctx:?}"
                            );
                        }
                        if ctx.already_replaced || !ctx.has_visit_type {
                            assert!(!allowed.contains(&VisitAction::Rebook), "{state:?} {ctx:?}");
                        }
                        if !ctx.has_visit_type {
                            assert!(
                                !allowed.contains(&VisitAction::Reschedule),
                                "{state:?} {ctx:?}"
                            );
                        }
                        if status == AppointmentStatus::Scheduled
                            && ctx.is_today
                            && flow != Some(VisitFlow::CheckedOut)
                        {
                            assert_eq!(
                                transition(state, VisitAction::CheckOut, ctx),
                                Ok(VisitState {
                                    status: AppointmentStatus::Completed,
                                    flow: Some(VisitFlow::CheckedOut),
                                    confirmation,
                                }),
                                "{state:?} {ctx:?}"
                            );
                        }
                        if status == AppointmentStatus::Completed
                            && flow == Some(VisitFlow::CheckedOut)
                        {
                            assert!(
                                !allowed.contains(&VisitAction::Reschedule),
                                "{state:?} {ctx:?}"
                            );
                            let expected = if ctx.has_visit_type {
                                VisitRefusal::AppointmentNotScheduled
                            } else {
                                VisitRefusal::NoVisitTypeToReschedule
                            };
                            assert_eq!(
                                transition(state, VisitAction::Reschedule, ctx),
                                Err(expected),
                                "{state:?} {ctx:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn from_event_round_trips_only_stored_event_types() {
        const STORED: &[&str] = &[
            "booked",
            "confirmed",
            "left message",
            "unconfirmed",
            "arrived",
            "seated",
            "checked out",
            "no-show",
            "cancelled",
            "rescheduled",
            "completed",
        ];
        for action in VisitAction::ALL {
            match action.event_type() {
                Some(name) => {
                    assert!(STORED.contains(&name), "{name}");
                    assert_eq!(VisitAction::from_event(name), Some(action), "{name}");
                }
                None => assert_eq!(action, VisitAction::Rebook),
            }
        }
        assert!(VisitAction::UndoBooking.event_type().is_none());
        for name in ["rebooked", "undo booking", "undone", "tz_recomputed", ""] {
            assert!(VisitAction::from_event(name).is_none(), "{name}");
        }
    }
}
