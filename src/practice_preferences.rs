use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::commands::{self, CommandError, CommandRequest, Reader};
use crate::dates::instant_text;
use crate::db::Db;
use crate::permissions::Permission;

pub const COMMAND_MENU_OVERLAY_KEY: &str = "command_menu_overlay";
pub const PERIO_THRESHOLDS_KEY: &str = "perio_thresholds";
pub const ANALYTICS_GOALS_KEY: &str = "analytics_goals";
pub const MAX_OVERLAY_BYTES: usize = 65_536;
pub const DEFAULT_PERIO_WARN_MM: u8 = 4;
pub const DEFAULT_PERIO_ALERT_MM: u8 = 6;
pub const MIN_PERIO_THRESHOLD_MM: u8 = 1;
pub const MAX_PERIO_THRESHOLD_MM: u8 = 15;
pub const MAX_MONTHLY_PRODUCTION_GOAL_CENTS: i64 = 10_000_000_000;

const SET_COMMAND_MENU_OVERLAY: &str = "set_command_menu_overlay";
const SET_PERIO_THRESHOLDS: &str = "set_perio_thresholds";
const SET_ANALYTICS_GOALS: &str = "set_analytics_goals";
const PRACTICE_PREFERENCE_TABLE: &str = "practice_preference";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerioThresholds {
    pub perio_warn_mm: u8,
    pub perio_alert_mm: u8,
}

impl Default for PerioThresholds {
    fn default() -> Self {
        Self {
            perio_warn_mm: DEFAULT_PERIO_WARN_MM,
            perio_alert_mm: DEFAULT_PERIO_ALERT_MM,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsGoals {
    pub monthly_production_goal_cents: Option<i64>,
    pub collection_rate_target_pct: Option<u8>,
    pub case_acceptance_target_pct: Option<u8>,
    pub hygiene_reappointment_target_pct: Option<u8>,
    pub schedule_utilization_target_pct: Option<u8>,
    pub no_show_rate_max_pct: Option<u8>,
}

#[derive(Debug)]
pub enum PracticePreferenceError {
    InvalidOverlayJson,
    OverlayNotObject,
    OverlayTooLarge { bytes: usize, limit: usize },
    InvalidPerioThresholds { warn_mm: u8, alert_mm: u8 },
    InvalidAnalyticsGoals(&'static str),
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

pub fn set_perio_thresholds(
    db: &Db,
    request: &CommandRequest,
    thresholds: PerioThresholds,
) -> Result<PerioThresholds, CommandError> {
    let stored = commands::run_refusable_practice_wide(
        db,
        SET_PERIO_THRESHOLDS,
        request,
        Permission::SetupCatalog,
        None,
        |db, command_id| {
            validate_perio_thresholds(thresholds)?;
            let now = instant_text(db.now_utc());
            let canonical = serde_json::to_string(&thresholds).map_err(|_| {
                PracticePreferenceError::InvalidPerioThresholds {
                    warn_mm: thresholds.perio_warn_mm,
                    alert_mm: thresholds.perio_alert_mm,
                }
            })?;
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
                    PERIO_THRESHOLDS_KEY,
                    canonical,
                    now,
                    request.user_id,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_PERIO_THRESHOLDS,
                PRACTICE_PREFERENCE_TABLE,
                PERIO_THRESHOLDS_KEY,
                None,
                command_id.id(),
            )?;
            Ok::<String, PracticePreferenceError>(canonical)
        },
    )?;
    serde_json::from_str::<PerioThresholds>(&stored).map_err(|_| {
        CommandError::PracticePreference(PracticePreferenceError::InvalidPerioThresholds {
            warn_mm: thresholds.perio_warn_mm,
            alert_mm: thresholds.perio_alert_mm,
        })
    })
}

pub fn perio_thresholds(db: &Db, reader: &Reader) -> Result<PerioThresholds, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    let stored: Option<String> = db
        .conn()
        .query_row(
            "SELECT value_json FROM practice_preference WHERE key = ?1",
            [PERIO_THRESHOLDS_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(CommandError::Database)?;
    match stored {
        Some(raw) => serde_json::from_str::<PerioThresholds>(&raw)
            .ok()
            .filter(|value| validate_perio_thresholds(*value).is_ok())
            .map(Ok)
            .unwrap_or_else(|| Ok(PerioThresholds::default())),
        None => Ok(PerioThresholds::default()),
    }
}

fn validate_perio_thresholds(thresholds: PerioThresholds) -> Result<(), PracticePreferenceError> {
    let warn = thresholds.perio_warn_mm;
    let alert = thresholds.perio_alert_mm;
    if warn < MIN_PERIO_THRESHOLD_MM || alert > MAX_PERIO_THRESHOLD_MM || warn >= alert {
        return Err(PracticePreferenceError::InvalidPerioThresholds {
            warn_mm: warn,
            alert_mm: alert,
        });
    }
    Ok(())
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

/// Set practice-wide analytics KPI targets (daily office goals live on `office`).
pub fn set_analytics_goals(
    db: &Db,
    request: &CommandRequest,
    goals: AnalyticsGoals,
) -> Result<AnalyticsGoals, CommandError> {
    let stored = commands::run_refusable_practice_wide(
        db,
        SET_ANALYTICS_GOALS,
        request,
        Permission::SetupOffice,
        None,
        |db, command_id| {
            validate_analytics_goals(goals)?;
            let now = instant_text(db.now_utc());
            let canonical = serde_json::to_string(&goals).map_err(|_| {
                PracticePreferenceError::InvalidAnalyticsGoals(
                    "Analytics goals must be valid JSON.",
                )
            })?;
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
                    ANALYTICS_GOALS_KEY,
                    canonical,
                    now,
                    request.user_id,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_ANALYTICS_GOALS,
                PRACTICE_PREFERENCE_TABLE,
                ANALYTICS_GOALS_KEY,
                None,
                command_id.id(),
            )?;
            Ok::<String, PracticePreferenceError>(canonical)
        },
    )?;
    serde_json::from_str::<AnalyticsGoals>(&stored).map_err(|_| {
        CommandError::PracticePreference(PracticePreferenceError::InvalidAnalyticsGoals(
            "Analytics goals could not be decoded.",
        ))
    })
}

/// Read practice-wide analytics KPI targets.
pub fn analytics_goals(db: &Db, reader: &Reader) -> Result<AnalyticsGoals, CommandError> {
    commands::sign_in(db, reader.user_id)?;
    let stored: Option<String> = db
        .conn()
        .query_row(
            "SELECT value_json FROM practice_preference WHERE key = ?1",
            [ANALYTICS_GOALS_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(CommandError::Database)?;
    match stored {
        Some(raw) => serde_json::from_str::<AnalyticsGoals>(&raw)
            .ok()
            .filter(|value| validate_analytics_goals(*value).is_ok())
            .map(Ok)
            .unwrap_or_else(|| Ok(AnalyticsGoals::default())),
        None => Ok(AnalyticsGoals::default()),
    }
}

fn validate_analytics_goals(goals: AnalyticsGoals) -> Result<(), PracticePreferenceError> {
    if let Some(cents) = goals.monthly_production_goal_cents
        && !(1..=MAX_MONTHLY_PRODUCTION_GOAL_CENTS).contains(&cents)
    {
        return Err(PracticePreferenceError::InvalidAnalyticsGoals(
            "Monthly production goal must be between $0.01 and $100,000,000.00.",
        ));
    }
    for (pct, message) in [
        (
            goals.collection_rate_target_pct,
            "Collection rate target must be between 1 and 100 percent.",
        ),
        (
            goals.case_acceptance_target_pct,
            "Case acceptance target must be between 1 and 100 percent.",
        ),
        (
            goals.hygiene_reappointment_target_pct,
            "Hygiene reappointment target must be between 1 and 100 percent.",
        ),
        (
            goals.schedule_utilization_target_pct,
            "Schedule utilization target must be between 1 and 100 percent.",
        ),
    ] {
        if let Some(value) = pct
            && !(1..=100).contains(&value)
        {
            return Err(PracticePreferenceError::InvalidAnalyticsGoals(message));
        }
    }
    if let Some(value) = goals.no_show_rate_max_pct
        && value > 100
    {
        return Err(PracticePreferenceError::InvalidAnalyticsGoals(
            "No-show rate limit must be between 0 and 100 percent.",
        ));
    }
    Ok(())
}
