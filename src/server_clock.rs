use std::fmt;

use chrono::{Duration, NaiveDateTime};
use rusqlite::OptionalExtension;

use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlInstant, instant_text};
use crate::db::Db;
use crate::permissions::{Access, Permission};

pub const TOLERANCE: Duration = Duration::minutes(2);

#[derive(Debug)]
pub enum ClockBehind {
    Behind {
        clock: NaiveDateTime,
        received_at: NaiveDateTime,
        command_id: String,
    },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ClockBehind {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl fmt::Display for ClockBehind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Behind {
                clock, received_at, ..
            } => {
                let minutes = ((*received_at - *clock).num_milliseconds() + 59_999) / 60_000;
                write!(
                    formatter,
                    "this computer's clock is {minutes} minutes behind the last recorded work: the clock reads {} and the newest command was received at {}. Fix the clock, or run `prakari-admin accept-clock --db <file>` to continue with this clock.",
                    instant_text(*clock),
                    instant_text(*received_at)
                )
            }
            Self::Database(failure) => failure.fmt(formatter),
        }
    }
}

#[derive(Debug)]
pub enum AcceptClockError {
    NothingToAccept,
    Database(rusqlite::Error),
    Command(CommandError),
}

impl From<rusqlite::Error> for AcceptClockError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl From<CommandError> for AcceptClockError {
    fn from(failure: CommandError) -> Self {
        Self::Command(failure)
    }
}

impl fmt::Display for AcceptClockError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingToAccept => formatter.write_str("nothing to accept"),
            Self::Database(failure) => failure.fmt(formatter),
            Self::Command(failure) => write!(formatter, "{failure:?}"),
        }
    }
}

fn newest(db: &Db) -> rusqlite::Result<Option<(String, NaiveDateTime)>> {
    db.conn()
        .query_row(
            "SELECT id, received_at FROM command ORDER BY received_at DESC, id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get::<_, SqlInstant>(1)?.0)),
        )
        .optional()
}

pub fn check(db: &Db) -> Result<(), ClockBehind> {
    let Some((command_id, received_at)) = newest(db)? else {
        return Ok(());
    };
    let clock = db.now_utc();
    if received_at - clock <= TOLERANCE {
        return Ok(());
    }
    let accepted: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM command WHERE operation = 'accept_clock' AND result = ?1)",
        [&command_id],
        |row| row.get(0),
    )?;
    if accepted {
        return Ok(());
    }
    Err(ClockBehind::Behind {
        clock,
        received_at,
        command_id,
    })
}

pub fn accept_clock(db: &Db, request: &CommandRequest) -> Result<String, AcceptClockError> {
    let Some((command_id, received_at)) = newest(db)? else {
        return Err(AcceptClockError::NothingToAccept);
    };
    if received_at - db.now_utc() <= TOLERANCE {
        return Err(AcceptClockError::NothingToAccept);
    }
    Ok(commands::run(
        db,
        "accept_clock",
        request,
        Access {
            permission: Permission::SecurityAdmin,
            office_id: None,
        },
        |db, command| {
            commands::audit_success(
                db,
                request,
                "accept_clock",
                "command",
                &command_id,
                None,
                command.id(),
            )?;
            Ok(command_id.clone())
        },
    )?)
}
