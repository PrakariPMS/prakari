use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, Reader};
use crate::dates::instant_text;
use crate::db::Db;
use crate::permissions::Permission;

pub const COMMAND_MENU_OVERLAY_KEY: &str = "command_menu_overlay";
pub const MAX_OVERLAY_BYTES: usize = 65_536;

const SET_COMMAND_MENU_OVERLAY: &str = "set_command_menu_overlay";
const PRACTICE_PREFERENCE_TABLE: &str = "practice_preference";

#[derive(Debug)]
pub enum PracticePreferenceError {
    InvalidOverlayJson,
    OverlayNotObject,
    OverlayTooLarge { bytes: usize, limit: usize },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for PracticePreferenceError {
    fn from(failure: rusqlite::Error) -> Self {
        PracticePreferenceError::Database(failure)
    }
}

impl From<PracticePreferenceError> for CommandError {
    fn from(failure: PracticePreferenceError) -> Self {
        match failure {
            PracticePreferenceError::Database(inner) => CommandError::Database(inner),
            other => CommandError::PracticePreference(other),
        }
    }
}

pub fn set_command_menu_overlay(
    db: &Db,
    request: &CommandRequest,
    overlay_json: Option<&str>,
) -> Result<Option<String>, CommandError> {
    let stored = commands::run_refusable_practice_wide(
        db,
        SET_COMMAND_MENU_OVERLAY,
        request,
        Permission::SetupCatalog,
        None,
        |db, command_id| {
            let now = instant_text(db.now_utc());
            let result = match overlay_json {
                Some(raw) => {
                    let canonical = validate_overlay_json(raw)?;
                    db.conn().execute(
                        "INSERT INTO practice_preference \
                         (key, value_json, updated_at, updated_by_user_id, command_id) \
                         VALUES (?1, ?2, ?3, ?4, ?5) \
                         ON CONFLICT (key) DO UPDATE SET \
                           value_json = excluded.value_json, \
                           updated_at = excluded.updated_at, \
                           updated_by_user_id = excluded.updated_by_user_id, \
                           command_id = excluded.command_id",
                        params![
                            COMMAND_MENU_OVERLAY_KEY,
                            canonical,
                            now,
                            request.user_id,
                            command_id.id(),
                        ],
                    )?;
                    canonical
                }
                None => {
                    db.conn().execute(
                        "DELETE FROM practice_preference WHERE key = ?1",
                        [COMMAND_MENU_OVERLAY_KEY],
                    )?;
                    String::new()
                }
            };
            commands::audit_success(
                db,
                request,
                SET_COMMAND_MENU_OVERLAY,
                PRACTICE_PREFERENCE_TABLE,
                COMMAND_MENU_OVERLAY_KEY,
                None,
                command_id.id(),
            )?;
            Ok::<String, PracticePreferenceError>(result)
        },
    )?;
    if stored.is_empty() {
        Ok(None)
    } else {
        Ok(Some(stored))
    }
}

pub fn command_menu_overlay(db: &Db, reader: &Reader) -> Result<Option<String>, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    db.conn()
        .query_row(
            "SELECT value_json FROM practice_preference WHERE key = ?1",
            [COMMAND_MENU_OVERLAY_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(CommandError::Database)
}

fn validate_overlay_json(raw: &str) -> Result<String, PracticePreferenceError> {
    if raw.len() > MAX_OVERLAY_BYTES {
        return Err(PracticePreferenceError::OverlayTooLarge {
            bytes: raw.len(),
            limit: MAX_OVERLAY_BYTES,
        });
    }
    let parsed: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| PracticePreferenceError::InvalidOverlayJson)?;
    if !parsed.is_object() {
        return Err(PracticePreferenceError::OverlayNotObject);
    }
    let canonical =
        serde_json::to_string(&parsed).map_err(|_| PracticePreferenceError::InvalidOverlayJson)?;
    if canonical.len() > MAX_OVERLAY_BYTES {
        return Err(PracticePreferenceError::OverlayTooLarge {
            bytes: canonical.len(),
            limit: MAX_OVERLAY_BYTES,
        });
    }
    Ok(canonical)
}
