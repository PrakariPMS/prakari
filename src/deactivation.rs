use chrono::NaiveDateTime;
use rusqlite::{OptionalExtension, params};

use crate::dates::SqlInstant;
use crate::db::Db;
use crate::lifecycle::{closed_list, closed_list_or_null};

pub(crate) const DEACTIVATION_STATE: &str = "deactivation state";
const DEACTIVATION_CLOSURE: &str = "deactivation closure";
pub(crate) const OPEN_EPISODE: &str = "reactivated_at IS NULL";

pub use prakari_rules::deactivation_lifecycle::{
    DeactivationClosure, DeactivationCtx, DeactivationEpisode, DeactivationEvent,
    DeactivationRefusal, DeactivationState, allowed_actions, events_of, replay, transition,
};

pub(crate) struct OpenEpisode {
    pub id: String,
    pub deactivated_by: String,
    pub deactivated_at: NaiveDateTime,
}

pub(crate) struct ListedDeactivation {
    pub user_id: String,
    pub name: String,
    pub deactivated_at: NaiveDateTime,
    pub deactivated_by: String,
}

pub(crate) enum ApplyFailure {
    Refused(DeactivationRefusal),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ApplyFailure {
    fn from(failure: rusqlite::Error) -> Self {
        ApplyFailure::Database(failure)
    }
}

pub fn stored_state(db: &Db, user_id: &str) -> rusqlite::Result<DeactivationState> {
    db.conn().query_row(
        "SELECT deactivation_state FROM user WHERE id = ?1",
        [user_id],
        |row| closed_list(row, 0, DEACTIVATION_STATE, DeactivationState::parse),
    )
}

pub fn episodes(db: &Db, user_id: &str) -> rusqlite::Result<Vec<DeactivationEpisode>> {
    let mut statement = db
        .conn()
        .prepare("SELECT closed_by FROM user_deactivation WHERE user_id = ?1 ORDER BY position")?;
    statement
        .query_map([user_id], |row| {
            Ok(DeactivationEpisode {
                closure: closed_list_or_null(
                    row,
                    0,
                    DEACTIVATION_CLOSURE,
                    DeactivationClosure::parse,
                )?,
            })
        })?
        .collect()
}

pub(crate) fn inconsistent(detail: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
        Some(detail.to_string()),
    )
}

pub(crate) fn require_consistent(db: &Db, user_id: &str) -> rusqlite::Result<()> {
    let stored = stored_state(db, user_id)?;
    let folded = replay(&events_of(&episodes(db, user_id)?))
        .map_err(|_| inconsistent("deactivation episodes do not replay"))?;
    if stored != folded {
        return Err(inconsistent("deactivation state does not match replay"));
    }
    Ok(())
}

pub(crate) fn apply(
    db: &Db,
    user_id: &str,
    event: DeactivationEvent,
    ctx: &DeactivationCtx,
    append: impl FnOnce(&Db) -> rusqlite::Result<()>,
) -> Result<(), ApplyFailure> {
    require_consistent(db, user_id)?;
    let before = stored_state(db, user_id)?;
    let next = transition(before, event, ctx).map_err(ApplyFailure::Refused)?;
    append(db)?;
    let recorded = episodes(db, user_id)?;
    if !recorded_event(event, &recorded) {
        return Err(ApplyFailure::Database(inconsistent(
            "deactivation episode does not record the event",
        )));
    }
    let folded = replay(&events_of(&recorded))
        .map_err(|_| inconsistent("deactivation replay refused the recorded episodes"))?;
    if folded != next {
        return Err(ApplyFailure::Database(inconsistent(
            "deactivation replay diverged from the transition",
        )));
    }
    write_state(db, user_id, folded)?;
    Ok(())
}

pub(crate) fn open_episode(db: &Db, user_id: &str) -> rusqlite::Result<Option<OpenEpisode>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT id, deactivated_by, deactivated_at FROM user_deactivation \
                 WHERE user_id = ?1 AND {OPEN_EPISODE}"
            ),
            [user_id],
            |row| {
                Ok(OpenEpisode {
                    id: row.get(0)?,
                    deactivated_by: row.get(1)?,
                    deactivated_at: row.get::<_, SqlInstant>(2)?.0,
                })
            },
        )
        .optional()
}

pub(crate) fn listed_deactivations(db: &Db) -> rusqlite::Result<Vec<ListedDeactivation>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT deactivation.user_id, user.name, deactivation.deactivated_at, \
                deactivation.deactivated_by \
         FROM user \
         JOIN user_deactivation deactivation ON deactivation.user_id = user.id \
         WHERE user.deactivation_state = ?1 AND deactivation.{OPEN_EPISODE} \
         ORDER BY deactivation.user_id"
    ))?;
    statement
        .query_map([DeactivationState::Deactivated.as_str()], |row| {
            Ok(ListedDeactivation {
                user_id: row.get(0)?,
                name: row.get(1)?,
                deactivated_at: row.get::<_, SqlInstant>(2)?.0,
                deactivated_by: row.get(3)?,
            })
        })?
        .collect()
}

fn recorded_event(event: DeactivationEvent, episodes: &[DeactivationEpisode]) -> bool {
    let Some(latest) = episodes.last() else {
        return false;
    };
    match event {
        DeactivationEvent::Deactivate => latest.closure.is_none(),
        DeactivationEvent::Undo => latest.closure == Some(DeactivationClosure::Undo),
        DeactivationEvent::Reactivate => latest.closure == Some(DeactivationClosure::Reactivate),
    }
}

fn write_state(db: &Db, user_id: &str, state: DeactivationState) -> rusqlite::Result<()> {
    let changed = db.conn().execute(
        "UPDATE user SET deactivation_state = ?1 WHERE id = ?2",
        params![state.as_str(), user_id],
    )?;
    if changed != 1 {
        return Err(inconsistent("deactivation state was not stored"));
    }
    Ok(())
}
