use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, FixedOffset, Local, TimeDelta};
use prakari::dates::instant_text;
use prakari::db::Clock;
use serde::{Deserialize, Serialize};

use crate::payload::ErrorPayload;
use crate::session::Sessions;
use crate::store::{Store, StoreStopped};

#[derive(Debug, Clone, Copy)]
enum SessionMode {
    System,
    Travel(i64),
    Frozen(Instant),
}

struct ClockState {
    origin: Instant,
    db_clock: Clock,
    session_mode: SessionMode,
}

impl ClockState {
    fn session_instant(&self) -> Instant {
        match self.session_mode {
            SessionMode::System => Instant::now(),
            SessionMode::Travel(offset_ms) => shift_instant(Instant::now(), offset_ms, self.origin),
            SessionMode::Frozen(instant) => instant,
        }
    }

    fn mode_name(&self) -> &'static str {
        match self.db_clock {
            Clock::System => "system",
            Clock::Fixed(_) => "freeze",
            Clock::Offset(_) => "travel",
        }
    }

    fn snapshot(&self) -> ClockSnapshot {
        let now = self.db_clock.now();
        let real = Local::now().fixed_offset();
        ClockSnapshot {
            mode: self.mode_name(),
            server_now: instant_text(now.naive_utc()),
            offset_ms: (now - real).num_milliseconds(),
        }
    }
}

#[derive(Clone)]
pub struct TestClock {
    store: Store,
    state: Arc<Mutex<ClockState>>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClockCommand {
    Freeze { at: Option<String> },
    Travel { at: String },
    Advance { ms: i64 },
    Reset {},
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ClockSnapshot {
    pub mode: &'static str,
    pub server_now: String,
    pub offset_ms: i64,
}

#[derive(Debug)]
pub enum ClockError {
    InvalidTimestamp(String),
    Store(StoreStopped),
}

impl TestClock {
    pub fn new(store: Store) -> Self {
        let state = ClockState {
            origin: Instant::now(),
            db_clock: Clock::System,
            session_mode: SessionMode::System,
        };
        TestClock {
            store,
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn sessions(&self) -> Sessions {
        let state = Arc::clone(&self.state);
        Sessions::with_clock(Arc::new(move || {
            state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .session_instant()
        }))
    }

    pub fn snapshot(&self) -> ClockSnapshot {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot()
    }

    pub async fn apply(&self, command: ClockCommand) -> Result<ClockSnapshot, ClockError> {
        let (next_db, next_session) = {
            let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            next_state(&guard, command)?
        };
        self.store
            .set_clock(next_db)
            .await
            .map_err(ClockError::Store)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.db_clock = next_db;
        guard.session_mode = next_session;
        Ok(guard.snapshot())
    }

    pub async fn reset(&self) -> Result<(), ClockError> {
        self.store
            .set_clock(Clock::System)
            .await
            .map_err(ClockError::Store)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.db_clock = Clock::System;
        guard.session_mode = SessionMode::System;
        Ok(())
    }
}

pub fn mount(app: Router, clock: TestClock) -> Router {
    let routes = Router::new()
        .route("/api/test/clock", get(read_clock).post(update_clock))
        .with_state(clock);
    app.merge(routes)
}

async fn read_clock(State(clock): State<TestClock>) -> Json<ClockSnapshot> {
    Json(clock.snapshot())
}

async fn update_clock(
    State(clock): State<TestClock>,
    body: Result<Json<ClockCommand>, JsonRejection>,
) -> Response {
    let Json(command) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorPayload {
                    error: "invalid_clock".to_string(),
                    message: Some("invalid clock command".to_string()),
                }),
            )
                .into_response();
        }
    };
    match clock.apply(command).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(ClockError::InvalidTimestamp(text)) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorPayload {
                error: "invalid_clock".to_string(),
                message: Some(format!("invalid RFC3339 timestamp: {text}")),
            }),
        )
            .into_response(),
        Err(ClockError::Store(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorPayload {
                error: "internal".to_string(),
                message: None,
            }),
        )
            .into_response(),
    }
}

fn next_state(
    current: &ClockState,
    command: ClockCommand,
) -> Result<(Clock, SessionMode), ClockError> {
    match command {
        ClockCommand::Reset {} => Ok((Clock::System, SessionMode::System)),
        ClockCommand::Travel { at } => {
            let target = parse_rfc3339(&at)?;
            let delta = target - Local::now().fixed_offset();
            Ok((
                Clock::Offset(delta),
                SessionMode::Travel(delta.num_milliseconds()),
            ))
        }
        ClockCommand::Freeze { at } => {
            let now = current.db_clock.now();
            let target = match at {
                Some(text) => parse_rfc3339(&text)?,
                None => now,
            };
            let delta_ms = (target - now).num_milliseconds();
            let frozen = shift_instant(current.session_instant(), delta_ms, current.origin);
            Ok((Clock::Fixed(target), SessionMode::Frozen(frozen)))
        }
        ClockCommand::Advance { ms } => {
            let delta = TimeDelta::milliseconds(ms);
            match current.db_clock {
                Clock::Fixed(instant) => {
                    let frozen = shift_instant(current.session_instant(), ms, current.origin);
                    Ok((Clock::Fixed(instant + delta), SessionMode::Frozen(frozen)))
                }
                Clock::System => Ok((Clock::Offset(delta), SessionMode::Travel(ms))),
                Clock::Offset(existing) => {
                    let next = existing + delta;
                    Ok((
                        Clock::Offset(next),
                        SessionMode::Travel(next.num_milliseconds()),
                    ))
                }
            }
        }
    }
}

fn parse_rfc3339(text: &str) -> Result<DateTime<FixedOffset>, ClockError> {
    DateTime::parse_from_rfc3339(text).map_err(|_| ClockError::InvalidTimestamp(text.to_string()))
}

fn shift_instant(base: Instant, ms: i64, origin: Instant) -> Instant {
    if ms >= 0 {
        base + Duration::from_millis(ms.unsigned_abs())
    } else {
        base.checked_sub(Duration::from_millis(ms.unsigned_abs()))
            .unwrap_or(origin)
    }
}
