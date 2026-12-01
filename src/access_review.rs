use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, Months, NaiveDate, NaiveDateTime};
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter};

use crate::access::{self, RoleDiff};
use crate::breakglass::{self, ReviewState};
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, instant_text};
use crate::db::{Db, SYSTEM_USER_ID};
use crate::deactivation;
use crate::local_time;
use crate::permissions::{
    self, Access, OverrideEffect, PERMISSION_MAP, Permission, READ_PERMISSION_MAP,
};

pub const NEW_OVERRIDE_DAYS: i64 = 7;
pub const UNUSED_PERMISSION_DAYS: i64 = 90;
pub const MAX_SECURITY_ADMINS: usize = 2;
const SECONDS_PER_DAY: i64 = 86_400;
pub const CHART_OPERATION_PERMISSIONS: [Permission; 2] =
    [Permission::ChartView, Permission::ChartViewSummary];

const SECURITY_ADMIN_HOLDERS: &str = "security_admin_holders";
const DEACTIVATED_SECURITY_ADMIN_HOLDERS: &str = "deactivated_security_admin_holders";
const OVERRIDE_COUNTS: &str = "override_counts";
const NEW_OVERRIDES: &str = "new_overrides";
const MODIFIED_ROLES: &str = "modified_roles";
const ACKNOWLEDGED_CONFLICTS: &str = "acknowledged_conflicts";
const UNUSED_PERMISSIONS: &str = "unused_permissions";
const REPEATED_DENIALS: &str = "repeated_denials";
const CHART_OPENS_WITHOUT_CAUSE: &str = "chart_opens_without_cause";
const SOLE_ADMIN_SELF_EDITS: &str = "sole_admin_self_edits";
const SAME_DAY_SOLE_ADMIN_REVERSALS: &str = "same_day_sole_admin_reversals";
const FLAGGED_BREAKGLASS_USES: &str = "flagged_breakglass_uses";
const MONTHLY_WRITE_OFF_REVIEW: &str = "monthly_write_off_review";
const VIEW_AUDIT: Access = Access {
    permission: Permission::SecurityAuditView,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityAdminHolders {
    pub user_ids: Vec<String>,
    pub more_than_two: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeactivatedSecurityAdmin {
    pub user_id: String,
    pub name: String,
    pub role_names: Vec<String>,
    pub deactivated_at: NaiveDateTime,
    pub deactivated_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideCount {
    pub user_id: String,
    pub grants: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideCreated {
    pub override_id: String,
    pub user_id: String,
    pub permission: Permission,
    pub effect: OverrideEffect,
    pub permanent: bool,
    pub granted_by: String,
    pub command_id: String,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifiedRole {
    pub role_id: String,
    pub name: String,
    pub diff: Option<RoleDiff>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcknowledgedConflict {
    pub acknowledgement_id: String,
    pub user_id: String,
    pub collects: Permission,
    pub controls: Permission,
    pub reason: String,
    pub acknowledged_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedPermission {
    pub user_id: String,
    pub permission: Permission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DenialWindow {
    pub days: i64,
    pub min_denials: i64,
}

impl Default for DenialWindow {
    fn default() -> Self {
        DenialWindow {
            days: 30,
            min_denials: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatedDenial {
    pub role_id: String,
    pub role_name: String,
    pub permission: Permission,
    pub denials: i64,
    pub users: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartOpenWindow {
    pub lookback_days: i64,
    pub margin_days: i64,
}

impl Default for ChartOpenWindow {
    fn default() -> Self {
        ChartOpenWindow {
            lookback_days: 30,
            margin_days: 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartOpen {
    pub audit_event_id: String,
    pub user_id: String,
    pub patient_id: String,
    pub operation: String,
    pub opened_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfEdit {
    pub command_id: String,
    pub user_id: String,
    pub operation: String,
    pub edited_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameDaySoleAdminReversal {
    pub user_id: String,
    pub other_user_id: String,
    pub removal_command_id: String,
    pub self_edit_command_id: String,
    pub reversal_command_id: String,
    pub day: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlaggedBreakglassUse {
    pub use_id: String,
    pub user_id: String,
    pub patient_id: String,
    pub reason_code: String,
    pub note: String,
    pub started_at: NaiveDateTime,
    pub reviewer_id: String,
    pub reviewed_at: NaiveDateTime,
    pub review_note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewMonth {
    first_day: NaiveDate,
    following_first_day: NaiveDate,
}

impl ReviewMonth {
    pub fn new(year: i32, month: u32) -> Option<ReviewMonth> {
        let first_day = NaiveDate::from_ymd_opt(year, month, 1)?;
        let following_first_day = first_day.checked_add_months(Months::new(1))?;
        Some(ReviewMonth {
            first_day,
            following_first_day,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentKind {
    ContractualWriteOff,
    PatientAdjustment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentReviewLine {
    pub journal_line_id: i64,
    pub entry_id: String,
    pub kind: AdjustmentKind,
    pub front_desk: bool,
    pub amount_cents: i64,
    pub patient_id: Option<String>,
    pub posted_by: String,
    pub office_id: String,
    pub occurred_on: NaiveDate,
}

fn query<T>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    rows: impl FnOnce(&Db) -> rusqlite::Result<T>,
) -> Result<T, CommandError> {
    commands::read(db, reader, operation, VIEW_AUDIT, ReadTarget::Query, rows)
}

fn since(db: &Db, days: i64) -> SqlInstant {
    SqlInstant(db.now_utc() - Duration::days(days))
}

pub fn security_admin_holders(
    db: &Db,
    reader: &Reader,
) -> Result<SecurityAdminHolders, CommandError> {
    query(db, reader, SECURITY_ADMIN_HOLDERS, |db| {
        let user_ids = access::security_admin_holders(db)?;
        let more_than_two = user_ids.len() > MAX_SECURITY_ADMINS;
        Ok(SecurityAdminHolders {
            user_ids,
            more_than_two,
        })
    })
}

pub fn deactivated_security_admin_holders(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<DeactivatedSecurityAdmin>, CommandError> {
    query(db, reader, DEACTIVATED_SECURITY_ADMIN_HOLDERS, |db| {
        let holders: BTreeSet<String> = access::users_who_would_hold_security_admin(db)?
            .into_iter()
            .collect();
        let open = deactivation::listed_deactivations(db)?;
        let mut listed = Vec::new();
        for row in open {
            let deactivation::ListedDeactivation {
                user_id,
                name,
                deactivated_at,
                deactivated_by,
            } = row;
            if !holders.contains(&user_id) {
                continue;
            }
            let role_names =
                permissions::current_role_names_granting(db, &user_id, Permission::SecurityAdmin)?;
            if role_names.is_empty() {
                continue;
            }
            listed.push(DeactivatedSecurityAdmin {
                user_id,
                name,
                role_names,
                deactivated_at,
                deactivated_by,
            });
        }
        Ok(listed)
    })
}

pub fn override_counts(db: &Db, reader: &Reader) -> Result<Vec<OverrideCount>, CommandError> {
    query(db, reader, OVERRIDE_COUNTS, |db| {
        db.conn()
            .prepare(
                "SELECT user_id, COUNT(*) FROM user_override \
                 WHERE effect = 'grant' AND (expires_at IS NULL OR ?1 < expires_at) \
                 GROUP BY user_id ORDER BY user_id",
            )?
            .query_map([SqlInstant(db.now_utc())], |row| {
                Ok(OverrideCount {
                    user_id: row.get(0)?,
                    grants: row.get(1)?,
                })
            })?
            .collect()
    })
}

pub fn new_overrides(
    db: &Db,
    reader: &Reader,
    days: i64,
) -> Result<Vec<OverrideCreated>, CommandError> {
    query(db, reader, NEW_OVERRIDES, |db| {
        db.conn()
            .prepare(
                "SELECT override.id, override.user_id, override.permission, override.effect, \
                        override.expires_at IS NULL, override.granted_by, command.id, \
                        command.received_at \
                 FROM user_override override \
                 JOIN audit_event audit ON audit.target_table = 'user_override' \
                                       AND audit.target_id = override.id \
                                       AND audit.action = 'add_override' \
                                       AND audit.outcome = 'success' \
                 JOIN command ON command.id = audit.command_id \
                 WHERE command.received_at >= ?1 \
                 ORDER BY command.received_at, override.position",
            )?
            .query_map([since(db, days)], |row| {
                Ok(OverrideCreated {
                    override_id: row.get(0)?,
                    user_id: row.get(1)?,
                    permission: row.get(2)?,
                    effect: row.get(3)?,
                    permanent: row.get(4)?,
                    granted_by: row.get(5)?,
                    command_id: row.get(6)?,
                    created_at: row.get::<_, SqlInstant>(7)?.0,
                })
            })?
            .collect()
    })
}

pub fn modified_roles(db: &Db, reader: &Reader) -> Result<Vec<ModifiedRole>, CommandError> {
    query(db, reader, MODIFIED_ROLES, |db| {
        let roles = db
            .conn()
            .prepare("SELECT id, name FROM role WHERE modified = 1 ORDER BY name, id")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        roles
            .into_iter()
            .map(|(role_id, name)| {
                Ok(ModifiedRole {
                    diff: access::role_diff(db, &role_id)?,
                    role_id,
                    name,
                })
            })
            .collect()
    })
}

pub fn acknowledged_conflicts(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<AcknowledgedConflict>, CommandError> {
    query(db, reader, ACKNOWLEDGED_CONFLICTS, |db| {
        db.conn()
            .prepare(
                "SELECT id, user_id, collects, controls, reason, acknowledged_by \
                 FROM conflict_acknowledgement ORDER BY position",
            )?
            .query_map([], |row| {
                Ok(AcknowledgedConflict {
                    acknowledgement_id: row.get(0)?,
                    user_id: row.get(1)?,
                    collects: row.get(2)?,
                    controls: row.get(3)?,
                    reason: row.get(4)?,
                    acknowledged_by: row.get(5)?,
                })
            })?
            .collect()
    })
}

pub fn unused_permissions(
    db: &Db,
    reader: &Reader,
    days: i64,
) -> Result<Vec<UnusedPermission>, CommandError> {
    query(db, reader, UNUSED_PERMISSIONS, |db| {
        let mut unused = Vec::new();
        for user_id in human_user_ids(db)? {
            let exercised = successful_operations(db, &user_id, since(db, days))?;
            for permission in permissions::held_at_any_office(db, &user_id)? {
                let operations = operations_exercising(permission);
                if !operations.is_empty() && operations.is_disjoint(&exercised) {
                    unused.push(UnusedPermission {
                        user_id: user_id.clone(),
                        permission,
                    });
                }
            }
        }
        Ok(unused)
    })
}

fn human_user_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    db.conn()
        .prepare("SELECT id FROM user WHERE id <> ?1 ORDER BY id")?
        .query_map([SYSTEM_USER_ID], |row| row.get(0))?
        .collect()
}

fn successful_operations(
    db: &Db,
    user_id: &str,
    since: SqlInstant,
) -> rusqlite::Result<BTreeSet<String>> {
    db.conn()
        .prepare(
            "SELECT action FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'success' AND occurred_at >= ?2 \
             UNION \
             SELECT operation FROM command WHERE user_id = ?1 AND received_at >= ?2",
        )?
        .query_map(params![user_id, since], |row| row.get(0))?
        .collect()
}

fn operations_exercising(held: Permission) -> BTreeSet<String> {
    PERMISSION_MAP
        .iter()
        .chain(READ_PERMISSION_MAP)
        .filter(|(_, required)| permissions::satisfied_by(*required, &[held]))
        .map(|(operation, _)| operation.to_string())
        .collect()
}

pub fn repeated_denials(
    db: &Db,
    reader: &Reader,
    window: &DenialWindow,
) -> Result<Vec<RepeatedDenial>, CommandError> {
    query(db, reader, REPEATED_DENIALS, |db| {
        let assignments = role_assignments(db)?;
        let mut groups: BTreeMap<(String, Permission), BTreeMap<String, i64>> = BTreeMap::new();
        for denial in denials_since(db, since(db, window.days))? {
            let denied_on = local_time::the_practice_date_at(db, denial.at)?;
            let held_then: BTreeSet<&str> = assignments
                .iter()
                .filter(|assignment| {
                    assignment.user_id == denial.user_id && assignment.covers(denied_on)
                })
                .map(|assignment| assignment.role_id.as_str())
                .collect();
            for role_id in held_then {
                *groups
                    .entry((role_id.to_string(), denial.permission))
                    .or_default()
                    .entry(denial.user_id.clone())
                    .or_default() += 1;
            }
        }
        let names = role_names(db)?;
        let mut repeated: Vec<RepeatedDenial> = groups
            .into_iter()
            .map(|((role_id, permission), by_user)| RepeatedDenial {
                role_name: names.get(&role_id).cloned().unwrap_or_default(),
                role_id,
                permission,
                denials: by_user.values().sum(),
                users: by_user.len() as i64,
            })
            .filter(|group| group.denials >= window.min_denials)
            .collect();
        repeated.sort_by(|left, right| {
            right
                .denials
                .cmp(&left.denials)
                .then_with(|| left.role_id.cmp(&right.role_id))
                .then_with(|| left.permission.as_str().cmp(right.permission.as_str()))
        });
        Ok(repeated)
    })
}

struct Denial {
    user_id: String,
    permission: Permission,
    at: NaiveDateTime,
}

struct RoleAssignment {
    user_id: String,
    role_id: String,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
}

impl RoleAssignment {
    fn covers(&self, day: NaiveDate) -> bool {
        self.effective_from <= day && self.effective_to.is_none_or(|ended| day < ended)
    }
}

fn denials_since(db: &Db, since: SqlInstant) -> rusqlite::Result<Vec<Denial>> {
    db.conn()
        .prepare(
            "SELECT user_id, permission, occurred_at FROM audit_event \
             WHERE outcome = 'denied' AND permission IS NOT NULL AND occurred_at >= ?1",
        )?
        .query_map([since], |row| {
            Ok(Denial {
                user_id: row.get(0)?,
                permission: row.get(1)?,
                at: row.get::<_, SqlInstant>(2)?.0,
            })
        })?
        .collect()
}

fn role_assignments(db: &Db) -> rusqlite::Result<Vec<RoleAssignment>> {
    db.conn()
        .prepare("SELECT user_id, role_id, effective_from, effective_to FROM user_role")?
        .query_map([], |row| {
            Ok(RoleAssignment {
                user_id: row.get(0)?,
                role_id: row.get(1)?,
                effective_from: row.get::<_, SqlDate>(2)?.0,
                effective_to: row.get::<_, Option<SqlDate>>(3)?.map(|ended| ended.0),
            })
        })?
        .collect()
}

fn role_names(db: &Db) -> rusqlite::Result<BTreeMap<String, String>> {
    db.conn()
        .prepare("SELECT id, name FROM role")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

pub fn chart_opens_without_cause(
    db: &Db,
    reader: &Reader,
    window: &ChartOpenWindow,
) -> Result<Vec<ChartOpen>, CommandError> {
    query(db, reader, CHART_OPENS_WITHOUT_CAUSE, |db| {
        let operations: Vec<&str> = READ_PERMISSION_MAP
            .iter()
            .filter(|(_, permission)| CHART_OPERATION_PERMISSIONS.contains(permission))
            .map(|(operation, _)| *operation)
            .collect();
        let placeholders = (3..3 + operations.len())
            .map(|number| format!("?{number}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut bound = vec![
            Value::Text(instant_text(since(db, window.lookback_days).0)),
            Value::Integer(window.margin_days * SECONDS_PER_DAY),
        ];
        bound.extend(
            operations
                .iter()
                .map(|operation| Value::from(operation.to_string())),
        );
        let opens = db
            .conn()
            .prepare(&format!(
                "SELECT audit.id, audit.user_id, audit.patient_id, audit.action, audit.occurred_at \
                 FROM audit_event audit \
                 WHERE audit.outcome = 'success' AND audit.patient_id IS NOT NULL \
                   AND audit.occurred_at >= ?1 AND audit.action IN ({placeholders}) \
                   AND NOT EXISTS (SELECT 1 FROM appointment \
                                   JOIN chart ON chart.id = appointment.chart_id \
                                   WHERE chart.patient_id = audit.patient_id \
                                     AND ABS(unixepoch(appointment.starts_local \
                                                       || appointment.start_utc_offset) \
                                             - unixepoch(audit.occurred_at)) <= ?2) \
                 ORDER BY audit.position"
            ))?
            .query_map(params_from_iter(bound), |row| {
                Ok(ChartOpen {
                    audit_event_id: row.get(0)?,
                    user_id: row.get(1)?,
                    patient_id: row.get(2)?,
                    operation: row.get(3)?,
                    opened_at: row.get::<_, SqlInstant>(4)?.0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let spans = breakglass::window_spans(db)?;
        Ok(opens
            .into_iter()
            .filter(|open| !covered_by_breakglass(&spans, open))
            .collect())
    })
}

fn covered_by_breakglass(spans: &[breakglass::WindowSpan], open: &ChartOpen) -> bool {
    spans.iter().any(|span| {
        span.user_id == open.user_id
            && span.patient_id == open.patient_id
            && breakglass::window_open_at(span.started_at, span.expires_at, open.opened_at)
    })
}

pub fn sole_admin_self_edits(db: &Db, reader: &Reader) -> Result<Vec<SelfEdit>, CommandError> {
    query(db, reader, SOLE_ADMIN_SELF_EDITS, |db| {
        db.conn()
            .prepare(
                "SELECT command.id, command.user_id, command.operation, command.received_at \
                 FROM access_self_edit JOIN command ON command.id = access_self_edit.command_id \
                 JOIN audit_event audit ON audit.command_id = command.id \
                   AND audit.outcome = 'success' \
                   AND audit.action = command.operation \
                 ORDER BY command.received_at, audit.position",
            )?
            .query_map([], |row| {
                Ok(SelfEdit {
                    command_id: row.get(0)?,
                    user_id: row.get(1)?,
                    operation: row.get(2)?,
                    edited_at: row.get::<_, SqlInstant>(3)?.0,
                })
            })?
            .collect()
    })
}

pub fn same_day_sole_admin_reversals(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<SameDaySoleAdminReversal>, CommandError> {
    query(db, reader, SAME_DAY_SOLE_ADMIN_REVERSALS, |db| {
        let windows = sole_admin_windows(db)?;
        let edits = sole_admin_self_edit_commands(db)?;
        let mut rows = Vec::new();
        for window in windows {
            let reversals = window_reversals(db, &window)?;
            for edit in edits.iter().filter(|edit| edit.user_id == window.actor_id) {
                if !happened_before(
                    window.removal_at,
                    window.removal_audit_position,
                    edit.at,
                    edit.audit_position,
                ) {
                    continue;
                }
                for reversal in &reversals {
                    if !happened_before(
                        edit.at,
                        edit.audit_position,
                        reversal.at,
                        reversal.audit_position,
                    ) {
                        continue;
                    }
                    let Some(day) = one_practice_day(db, window.removal_at, edit.at, reversal.at)?
                    else {
                        continue;
                    };
                    let key = (
                        window.removal_audit_position,
                        edit.audit_position,
                        reversal.audit_position,
                    );
                    rows.push((
                        key,
                        SameDaySoleAdminReversal {
                            user_id: window.actor_id.clone(),
                            other_user_id: window.removed_user_id.clone(),
                            removal_command_id: window.removal_command_id.clone(),
                            self_edit_command_id: edit.command_id.clone(),
                            reversal_command_id: reversal.command_id.clone(),
                            day,
                        },
                    ));
                }
            }
        }
        rows.sort_by_key(|(key, _)| *key);
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    })
}

struct SoleAdminWindow {
    actor_id: String,
    removed_user_id: String,
    removal_command_id: String,
    removal_operation: String,
    removal_at: NaiveDateTime,
    removal_audit_position: i64,
}

struct WindowReversal {
    command_id: String,
    at: NaiveDateTime,
    audit_position: i64,
}

struct SoleAdminSelfEditCommand {
    user_id: String,
    command_id: String,
    at: NaiveDateTime,
    audit_position: i64,
}

fn happened_before(
    earlier_at: NaiveDateTime,
    earlier_audit_position: i64,
    later_at: NaiveDateTime,
    later_audit_position: i64,
) -> bool {
    (earlier_at, earlier_audit_position) < (later_at, later_audit_position)
}

fn one_practice_day(
    db: &Db,
    removal_at: NaiveDateTime,
    edit_at: NaiveDateTime,
    reversal_at: NaiveDateTime,
) -> rusqlite::Result<Option<NaiveDate>> {
    let removal_day = local_time::the_practice_date_at(db, removal_at)?;
    let edit_day = local_time::the_practice_date_at(db, edit_at)?;
    let reversal_day = local_time::the_practice_date_at(db, reversal_at)?;
    if removal_day == edit_day && edit_day == reversal_day {
        Ok(Some(removal_day))
    } else {
        Ok(None)
    }
}

fn sole_admin_windows(db: &Db) -> rusqlite::Result<Vec<SoleAdminWindow>> {
    db.conn()
        .prepare(
            "SELECT window.actor_id, window.removed_user_id, window.removal_command_id, \
                    removal.operation, removal.received_at, removal_audit.position \
             FROM sole_admin_window window \
             JOIN command removal ON removal.id = window.removal_command_id \
             JOIN audit_event removal_audit ON removal_audit.command_id = removal.id \
               AND removal_audit.outcome = 'success' \
               AND removal_audit.action = removal.operation",
        )?
        .query_map([], |row| {
            Ok(SoleAdminWindow {
                actor_id: row.get(0)?,
                removed_user_id: row.get(1)?,
                removal_command_id: row.get(2)?,
                removal_operation: row.get(3)?,
                removal_at: row.get::<_, SqlInstant>(4)?.0,
                removal_audit_position: row.get(5)?,
            })
        })?
        .collect()
}

fn window_reversals(db: &Db, window: &SoleAdminWindow) -> rusqlite::Result<Vec<WindowReversal>> {
    match window.removal_operation.as_str() {
        "deactivate_user" => deactivation_window_reversals(db, &window.removal_command_id),
        "end_role" => {
            restored_role_assignments(db, &window.removal_command_id, &window.removed_user_id)
        }
        _ => Ok(Vec::new()),
    }
}

fn reversal_at(row: &rusqlite::Row) -> rusqlite::Result<WindowReversal> {
    Ok(WindowReversal {
        command_id: row.get(0)?,
        at: row.get::<_, SqlInstant>(1)?.0,
        audit_position: row.get(2)?,
    })
}

fn deactivation_window_reversals(
    db: &Db,
    removal_command_id: &str,
) -> rusqlite::Result<Vec<WindowReversal>> {
    db.conn()
        .prepare(
            "SELECT reversal.id, reversal.received_at, reversal_audit.position \
             FROM user_deactivation deactivation \
             JOIN command reversal ON reversal.id = deactivation.reactivation_command_id \
             JOIN audit_event reversal_audit ON reversal_audit.command_id = reversal.id \
               AND reversal_audit.outcome = 'success' \
               AND reversal_audit.action = reversal.operation \
             WHERE deactivation.command_id = ?1 \
               AND reversal.operation IN ('undo_deactivation', 'reactivate_user')",
        )?
        .query_map([removal_command_id], reversal_at)?
        .collect()
}

fn restored_role_assignments(
    db: &Db,
    removal_command_id: &str,
    removed_user_id: &str,
) -> rusqlite::Result<Vec<WindowReversal>> {
    db.conn()
        .prepare(
            "SELECT reversal.id, reversal.received_at, reversal_audit.position \
             FROM audit_event removal_audit \
             JOIN user_role ended ON ended.id = removal_audit.target_id \
             JOIN user_role restored ON restored.user_id = ended.user_id \
               AND restored.role_id = ended.role_id \
               AND restored.id <> ended.id \
             JOIN audit_event reversal_audit ON reversal_audit.target_table = 'user_role' \
               AND reversal_audit.target_id = restored.id \
               AND reversal_audit.outcome = 'success' \
               AND reversal_audit.action = 'assign_role' \
             JOIN command reversal ON reversal.id = reversal_audit.command_id \
             WHERE removal_audit.command_id = ?1 \
               AND removal_audit.outcome = 'success' \
               AND removal_audit.action = 'end_role' \
               AND removal_audit.target_table = 'user_role' \
               AND ended.user_id = ?2 \
               AND reversal.operation = 'assign_role'",
        )?
        .query_map(params![removal_command_id, removed_user_id], reversal_at)?
        .collect()
}

fn sole_admin_self_edit_commands(db: &Db) -> rusqlite::Result<Vec<SoleAdminSelfEditCommand>> {
    db.conn()
        .prepare(
            "SELECT command.user_id, command.id, command.received_at, audit.position \
             FROM access_self_edit \
             JOIN command ON command.id = access_self_edit.command_id \
             JOIN audit_event audit ON audit.command_id = command.id \
               AND audit.outcome = 'success' \
               AND audit.action = command.operation",
        )?
        .query_map([], |row| {
            Ok(SoleAdminSelfEditCommand {
                user_id: row.get(0)?,
                command_id: row.get(1)?,
                at: row.get::<_, SqlInstant>(2)?.0,
                audit_position: row.get(3)?,
            })
        })?
        .collect()
}

pub fn flagged_breakglass_uses(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<FlaggedBreakglassUse>, CommandError> {
    query(db, reader, FLAGGED_BREAKGLASS_USES, |db| {
        db.conn()
            .prepare(
                "SELECT id, user_id, patient_id, reason_code, note, started_at, reviewer_id, \
                        reviewed_at, review_note \
                 FROM breakglass_use WHERE review_state = ?1 ORDER BY position",
            )?
            .query_map([ReviewState::Flagged.as_str()], |row| {
                Ok(FlaggedBreakglassUse {
                    use_id: row.get(0)?,
                    user_id: row.get(1)?,
                    patient_id: row.get(2)?,
                    reason_code: row.get(3)?,
                    note: row.get(4)?,
                    started_at: row.get::<_, SqlInstant>(5)?.0,
                    reviewer_id: row.get(6)?,
                    reviewed_at: row.get::<_, SqlInstant>(7)?.0,
                    review_note: row.get(8)?,
                })
            })?
            .collect()
    })
}

pub fn monthly_write_off_review(
    db: &Db,
    reader: &Reader,
    month: ReviewMonth,
) -> Result<Vec<AdjustmentReviewLine>, CommandError> {
    query(db, reader, MONTHLY_WRITE_OFF_REVIEW, |db| {
        db.conn()
            .prepare(
                "SELECT line.id, line.entry_id, account.role, COALESCE(adj.front_desk, 0), \
                        line.debit_cents - line.credit_cents, \
                        COALESCE(chart.patient_id, adj.patient_id, fee.patient_id), \
                        entry.entered_by, line.office_id, entry.occurred_on \
                 FROM journal_line line \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 JOIN account ON account.id = line.account_id \
                 LEFT JOIN chart ON chart.id = line.chart_id \
                 LEFT JOIN patient_adjustment adj \
                   ON adj.entry_id = COALESCE(entry.reverses_id, entry.id) \
                 LEFT JOIN late_cancel_fee fee \
                   ON fee.waive_journal_entry_id = COALESCE(entry.reverses_id, entry.id) \
                 WHERE (account.role = 'contractual_write_off' \
                        OR (account.role = 'discount' \
                            AND (adj.id IS NOT NULL OR fee.id IS NOT NULL))) \
                   AND entry.occurred_on >= ?1 AND entry.occurred_on < ?2 \
                 ORDER BY entry.occurred_on, line.id",
            )?
            .query_map(
                params![SqlDate(month.first_day), SqlDate(month.following_first_day)],
                |row| {
                    let role: String = row.get(2)?;
                    let kind = if role == "contractual_write_off" {
                        AdjustmentKind::ContractualWriteOff
                    } else {
                        AdjustmentKind::PatientAdjustment
                    };
                    let front_desk = row.get::<_, i64>(3)? != 0;
                    Ok(AdjustmentReviewLine {
                        journal_line_id: row.get(0)?,
                        entry_id: row.get(1)?,
                        kind,
                        front_desk,
                        amount_cents: row.get(4)?,
                        patient_id: row.get(5)?,
                        posted_by: row.get(6)?,
                        office_id: row.get(7)?,
                        occurred_on: row.get::<_, SqlDate>(8)?.0,
                    })
                },
            )?
            .collect()
    })
}
