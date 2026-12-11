use std::collections::BTreeSet;

use chrono::Duration;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::credentials;
use crate::dates::{SqlDate, SqlInstant};
use crate::db::{Db, SYSTEM_USER_ID};
use crate::deactivation::{
    self, DeactivationClosure, DeactivationCtx, DeactivationEvent, DeactivationRefusal,
    DeactivationState,
};
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{self, Access, OverrideEffect, Permission, ROLE_TEMPLATES};
use crate::second_factor;
use crate::sessions::{self, SystemEndReason};

pub const OVERRIDE_DAYS: i64 = 30;
pub const MIN_REASON_CHARS: usize = 10;
pub const COLLECTING: [Permission; 2] = [Permission::MoneyReceive, Permission::ClaimPostPayment];
pub const CONTROLLING: [Permission; 4] = [
    Permission::MoneyDeposit,
    Permission::MoneyReverseAny,
    Permission::MoneyClosePeriod,
    Permission::MoneyRefund,
];

const ASSIGN_ROLE: &str = "assign_role";
const END_ROLE: &str = "end_role";
const ADD_OVERRIDE: &str = "add_override";
const EDIT_ROLE: &str = "edit_role";
const ACKNOWLEDGE_CONFLICT: &str = "acknowledge_conflict";
const DEACTIVATE_USER: &str = "deactivate_user";
const UNDO_DEACTIVATION: &str = "undo_deactivation";
const REACTIVATE_USER: &str = "reactivate_user";
const LIST_USERS: &str = "list_users";
const USER_TABLE: &str = "user";
const ROLE_TABLE: &str = "role";
const USER_ROLE_TABLE: &str = "user_role";
const USER_OVERRIDE_TABLE: &str = "user_override";
const ACKNOWLEDGEMENT_TABLE: &str = "conflict_acknowledgement";
const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};
const ADMINISTER_SECURITY: Access = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

#[derive(Debug)]
pub enum AccessError {
    RoleRequired,
    UnknownUser,
    SystemUser,
    UnknownRole,
    UnknownAssignment,
    AssignmentAlreadyEnded,
    SelfEdit,
    ReasonTooShort,
    SecondReasonTooShort,
    NotAConflict,
    UnacknowledgedConflicts(Vec<Conflict>),
    HumanUserExists,
    LastSecurityAdmin,
    AlreadyAcknowledged,
    SelfDeactivation,
    AlreadyDeactivated,
    NotDeactivated,
    NotTheDeactivator,
    DeactivationNotToday,
    Database(rusqlite::Error),
}

crate::commands::command_error_impl!(AccessError => Access);

impl From<DeactivationRefusal> for AccessError {
    fn from(refusal: DeactivationRefusal) -> Self {
        match refusal {
            DeactivationRefusal::AlreadyDeactivated => AccessError::AlreadyDeactivated,
            DeactivationRefusal::NotDeactivated => AccessError::NotDeactivated,
            DeactivationRefusal::NotTheDeactivator => AccessError::NotTheDeactivator,
            DeactivationRefusal::DeactivationNotToday => AccessError::DeactivationNotToday,
        }
    }
}

impl From<deactivation::ApplyFailure> for CommandError {
    fn from(failure: deactivation::ApplyFailure) -> Self {
        match failure {
            deactivation::ApplyFailure::Refused(refusal) => AccessError::from(refusal).into(),
            deactivation::ApplyFailure::Database(failure) => CommandError::Database(failure),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub user_id: String,
    pub collects: Permission,
    pub controls: Permission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoleAssignment<'a> {
    pub user_id: &'a str,
    pub role_id: &'a str,
    pub office_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewOverride<'a> {
    pub user_id: &'a str,
    pub permission: Permission,
    pub effect: OverrideEffect,
    pub reason: &'a str,
    pub permanent_reason: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictAcknowledgement<'a> {
    pub user_id: &'a str,
    pub collects: Permission,
    pub controls: Permission,
    pub reason: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleDiff {
    pub template_key: String,
    pub added: Vec<Permission>,
    pub removed: Vec<Permission>,
}

#[doc(hidden)]
pub struct Role {
    id: String,
    assignable_by_manager: bool,
}

struct Assignment {
    user_id: String,
    assignable_by_manager: bool,
    effective_to: Option<SqlDate>,
}

pub fn assign_role(
    db: &Db,
    request: &CommandRequest,
    assignment: &RoleAssignment,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        ASSIGN_ROLE,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_role_holder(db, assignment.user_id)?;
            let role = role_by_id(db, assignment.role_id)?.ok_or(AccessError::UnknownRole)?;
            allow_self_edit(db, request, command_id, assignment.user_id)?;
            let id = grant_role(
                db,
                request.user_id,
                assignment.user_id,
                &role,
                assignment.office_id,
            )?;
            commands::audit_success(
                db,
                request,
                ASSIGN_ROLE,
                USER_ROLE_TABLE,
                &id,
                None,
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn end_role(
    db: &Db,
    request: &CommandRequest,
    assignment_id: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        END_ROLE,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let assignment =
                load_assignment(db, assignment_id)?.ok_or(AccessError::UnknownAssignment)?;
            if !assignment.assignable_by_manager {
                commands::require_permission(db, request.user_id, &ADMINISTER_SECURITY)?;
            }
            allow_self_edit(db, request, command_id, &assignment.user_id)?;
            let today = local_time::the_practice_today(db)?;
            if assignment
                .effective_to
                .is_some_and(|ended| ended.0 <= today)
            {
                return Err(AccessError::AssignmentAlreadyEnded.into());
            }
            let holders_before = security_admin_holders(db)?;
            keeping_a_security_admin(db, |db| {
                db.conn().execute(
                    "UPDATE user_role SET effective_to = MAX(effective_from, ?1) WHERE id = ?2",
                    params![SqlDate(today), assignment_id],
                )
            })?;
            record_sole_admin_window(
                db,
                command_id.id(),
                request.user_id,
                &assignment.user_id,
                &holders_before,
            )?;
            commands::audit_success(
                db,
                request,
                END_ROLE,
                USER_ROLE_TABLE,
                assignment_id,
                None,
                command_id,
            )?;
            Ok(assignment_id.to_string())
        },
    )
}

pub fn add_override(
    db: &Db,
    request: &CommandRequest,
    new_override: &NewOverride,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        ADD_OVERRIDE,
        request,
        ADMINISTER_SECURITY,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_reason(new_override.reason, AccessError::ReasonTooShort)?;
            if let Some(second) = new_override.permanent_reason {
                require_reason(second, AccessError::SecondReasonTooShort)?;
            }
            require_role_holder(db, new_override.user_id)?;
            allow_self_edit(db, request, command_id, new_override.user_id)?;
            let expires_at = match new_override.permanent_reason {
                Some(_) => None,
                None => Some(SqlInstant(db.now_utc() + Duration::days(OVERRIDE_DAYS))),
            };
            let id = new_ulid(db)?;
            keeping_a_security_admin(db, |db| {
                db.conn().execute(
                    "INSERT INTO user_override \
                     (id, position, user_id, permission, effect, reason, expires_at, \
                      permanent_reason, granted_by) \
                     VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM user_override), \
                             ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        id,
                        new_override.user_id,
                        new_override.permission.as_str(),
                        new_override.effect.as_str(),
                        new_override.reason,
                        expires_at,
                        new_override.permanent_reason,
                        request.user_id,
                    ],
                )
            })?;
            require_no_unacknowledged_conflicts(db, &[new_override.user_id.to_string()])?;
            commands::audit_success(
                db,
                request,
                ADD_OVERRIDE,
                USER_OVERRIDE_TABLE,
                &id,
                None,
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn edit_role(
    db: &Db,
    request: &CommandRequest,
    role_id: &str,
    permissions: &[Permission],
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        EDIT_ROLE,
        request,
        ADMINISTER_SECURITY,
        None,
        |db, command_id| -> Result<String, CommandError> {
            role_by_id(db, role_id)?.ok_or(AccessError::UnknownRole)?;
            let holders = current_holders(db, role_id)?;
            if holders.iter().any(|holder| holder == request.user_id) {
                allow_self_edit(db, request, command_id, request.user_id)?;
            }
            keeping_a_security_admin(db, |db| replace_permissions(db, role_id, permissions))?;
            db.conn()
                .execute("UPDATE role SET modified = 1 WHERE id = ?1", [role_id])?;
            require_no_unacknowledged_conflicts(db, &current_holders(db, role_id)?)?;
            commands::audit_success(
                db, request, EDIT_ROLE, ROLE_TABLE, role_id, None, command_id,
            )?;
            Ok(role_id.to_string())
        },
    )
}

pub fn acknowledge_conflict(
    db: &Db,
    request: &CommandRequest,
    acknowledgement: &ConflictAcknowledgement,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        ACKNOWLEDGE_CONFLICT,
        request,
        ADMINISTER_SECURITY,
        None,
        |db, command_id| -> Result<String, CommandError> {
            if !COLLECTING.contains(&acknowledgement.collects)
                || !CONTROLLING.contains(&acknowledgement.controls)
            {
                return Err(AccessError::NotAConflict.into());
            }
            require_reason(acknowledgement.reason, AccessError::ReasonTooShort)?;
            require_role_holder(db, acknowledgement.user_id)?;
            allow_self_edit(db, request, command_id, acknowledgement.user_id)?;
            if is_acknowledged(db, acknowledgement)? {
                return Err(AccessError::AlreadyAcknowledged.into());
            }
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO conflict_acknowledgement \
                 (id, position, user_id, collects, controls, reason, acknowledged_by) \
                 VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 \
                              FROM conflict_acknowledgement), ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    acknowledgement.user_id,
                    acknowledgement.collects.as_str(),
                    acknowledgement.controls.as_str(),
                    acknowledgement.reason,
                    request.user_id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                ACKNOWLEDGE_CONFLICT,
                ACKNOWLEDGEMENT_TABLE,
                &id,
                None,
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn deactivate_user(
    db: &Db,
    request: &CommandRequest,
    user_id: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        DEACTIVATE_USER,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_role_holder(db, user_id)?;
            require_reach_over(db, request.user_id, user_id)?;
            if sole_security_admin(db, user_id)? {
                return Err(AccessError::LastSecurityAdmin.into());
            }
            if request.user_id == user_id {
                return Err(AccessError::SelfDeactivation.into());
            }
            deactivation::require_consistent(db, user_id)?;
            let state = deactivation::stored_state(db, user_id)?;
            deactivation::transition(
                state,
                DeactivationEvent::Deactivate,
                &DeactivationCtx::IGNORED,
            )
            .map_err(AccessError::from)?;
            let holders_before = security_admin_holders(db)?;
            deactivation::apply(
                db,
                user_id,
                DeactivationEvent::Deactivate,
                &DeactivationCtx::IGNORED,
                |db| {
                    db.conn().execute(
                        "INSERT INTO user_deactivation \
                         (id, position, user_id, deactivated_at, deactivated_by, command_id) \
                         VALUES (?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM user_deactivation), ?1, ?2, ?3, ?4)",
                        params![
                            user_id,
                            SqlInstant(db.now_utc()),
                            request.user_id,
                            command_id.id(),
                            new_ulid(db)?,
                        ],
                    )?;
                    Ok(())
                },
            )?;
            record_sole_admin_window(
                db,
                command_id.id(),
                request.user_id,
                user_id,
                &holders_before,
            )?;
            sessions::end_user_sessions_in_tx(db, user_id, SystemEndReason::Deactivated)?;
            commands::audit_success(
                db,
                request,
                DEACTIVATE_USER,
                USER_TABLE,
                user_id,
                None,
                command_id,
            )?;
            Ok(user_id.to_string())
        },
    )
}

pub fn undo_deactivation(
    db: &Db,
    request: &CommandRequest,
    user_id: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        UNDO_DEACTIVATION,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_role_holder(db, user_id)?;
            require_reach_over(db, request.user_id, user_id)?;
            deactivation::require_consistent(db, user_id)?;
            let open = deactivation::open_episode(db, user_id)?;
            let state = deactivation::stored_state(db, user_id)?;
            let ctx = undo_context(db, open.as_ref(), request.user_id)?;
            deactivation::transition(state, DeactivationEvent::Undo, &ctx)
                .map_err(AccessError::from)?;
            require_no_unacknowledged_conflicts(db, &[user_id.to_string()])?;
            let open = open.ok_or_else(|| {
                CommandError::Database(deactivation::inconsistent(
                    "deactivation episode was not open",
                ))
            })?;
            deactivation::apply(db, user_id, DeactivationEvent::Undo, &ctx, |db| {
                close_deactivation(
                    db,
                    &open.id,
                    request.user_id,
                    command_id.id(),
                    DeactivationClosure::Undo,
                )
            })?;
            commands::audit_success(
                db,
                request,
                UNDO_DEACTIVATION,
                USER_TABLE,
                user_id,
                None,
                command_id,
            )?;
            Ok(user_id.to_string())
        },
    )
}

pub fn reactivate_user(
    db: &Db,
    request: &CommandRequest,
    user_id: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        REACTIVATE_USER,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_role_holder(db, user_id)?;
            require_reach_over(db, request.user_id, user_id)?;
            deactivation::require_consistent(db, user_id)?;
            let open = deactivation::open_episode(db, user_id)?;
            let state = deactivation::stored_state(db, user_id)?;
            deactivation::transition(
                state,
                DeactivationEvent::Reactivate,
                &DeactivationCtx::IGNORED,
            )
            .map_err(AccessError::from)?;
            require_no_unacknowledged_conflicts(db, &[user_id.to_string()])?;
            let open = open.ok_or_else(|| {
                CommandError::Database(deactivation::inconsistent(
                    "deactivation episode was not open",
                ))
            })?;
            deactivation::apply(
                db,
                user_id,
                DeactivationEvent::Reactivate,
                &DeactivationCtx::IGNORED,
                |db| {
                    close_deactivation(
                        db,
                        &open.id,
                        request.user_id,
                        command_id.id(),
                        DeactivationClosure::Reactivate,
                    )
                },
            )?;
            commands::audit_success(
                db,
                request,
                REACTIVATE_USER,
                USER_TABLE,
                user_id,
                None,
                command_id,
            )?;
            Ok(user_id.to_string())
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "UserActionPayload")]
pub enum UserAction {
    Deactivate,
    Undo,
    Reactivate,
    ClearSecondFactor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedUser {
    pub id: String,
    pub name: String,
    pub login: Option<String>,
    pub state: DeactivationState,
    pub allowed_actions: Vec<DeactivationEvent>,
    pub can_clear_second_factor: bool,
}

impl ListedUser {
    /// All actions offered to the reader for this user, combining lifecycle
    /// deactivation transitions with second-factor clearance eligibility.
    pub fn user_actions(&self) -> Vec<UserAction> {
        let mut actions: Vec<UserAction> = self
            .allowed_actions
            .iter()
            .map(|event| match event {
                DeactivationEvent::Deactivate => UserAction::Deactivate,
                DeactivationEvent::Undo => UserAction::Undo,
                DeactivationEvent::Reactivate => UserAction::Reactivate,
            })
            .collect();
        if self.can_clear_second_factor {
            actions.push(UserAction::ClearSecondFactor);
        }
        actions
    }
}

pub fn list_users(db: &Db, reader: &Reader) -> Result<Vec<ListedUser>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_USERS,
        MANAGE_USERS,
        ReadTarget::Query,
        |db| listed_users(db, reader.user_id),
    )
}

fn listed_users(db: &Db, reader_id: &str) -> Result<Vec<ListedUser>, CommandError> {
    let rows: Vec<(String, String, Option<String>)> = {
        let mut statement = db
            .conn()
            .prepare("SELECT id, name, login FROM user WHERE id <> ?1 ORDER BY name, id")?;
        let queried = statement.query_map([SYSTEM_USER_ID], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        queried.collect::<Result<Vec<_>, _>>()?
    };
    let mut listed = Vec::with_capacity(rows.len());
    for (id, name, login) in rows {
        let state = deactivation::stored_state(db, &id)?;
        let can_clear_second_factor = second_factor::can_clear_second_factor(db, reader_id, &id)?;
        listed.push(ListedUser {
            allowed_actions: offered_actions(db, reader_id, &id, state)?,
            can_clear_second_factor,
            id,
            name,
            login,
            state,
        });
    }
    Ok(listed)
}

fn offered_actions(
    db: &Db,
    reader_id: &str,
    user_id: &str,
    state: DeactivationState,
) -> Result<Vec<DeactivationEvent>, CommandError> {
    if !reader_reaches(db, reader_id, user_id)? {
        return Ok(Vec::new());
    }
    let open = deactivation::open_episode(db, user_id)?;
    let mut actions =
        deactivation::allowed_actions(state, &undo_context(db, open.as_ref(), reader_id)?);
    if reader_id == user_id || sole_security_admin(db, user_id)? {
        actions.retain(|event| *event != DeactivationEvent::Deactivate);
    }
    if return_blocked_by_conflicts(db, user_id)? {
        actions.retain(|event| {
            *event != DeactivationEvent::Undo && *event != DeactivationEvent::Reactivate
        });
    }
    Ok(actions)
}

fn return_blocked_by_conflicts(db: &Db, user_id: &str) -> Result<bool, CommandError> {
    match require_no_unacknowledged_conflicts(db, &[user_id.to_string()]) {
        Ok(()) => Ok(false),
        Err(AccessError::UnacknowledgedConflicts(_)) => Ok(true),
        Err(other) => Err(other.into()),
    }
}

fn reader_reaches(db: &Db, reader_id: &str, user_id: &str) -> Result<bool, CommandError> {
    match require_reach_over(db, reader_id, user_id) {
        Ok(()) => Ok(true),
        Err(CommandError::Forbidden {
            permission: Permission::SecurityAdmin,
        }) => Ok(false),
        Err(failure) => Err(failure),
    }
}

fn sole_security_admin(db: &Db, user_id: &str) -> Result<bool, CommandError> {
    Ok(security_admin_holders(db)? == [user_id])
}

pub fn role_diff(db: &Db, role_id: &str) -> rusqlite::Result<Option<RoleDiff>> {
    let template_key: Option<String> = db
        .conn()
        .query_row(
            "SELECT template_key FROM role WHERE id = ?1",
            [role_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let Some(template) =
        template_key.and_then(|key| ROLE_TEMPLATES.iter().find(|template| template.key == key))
    else {
        return Ok(None);
    };
    let current = role_permissions(db, role_id)?;
    let shipped: BTreeSet<Permission> = template.permissions.iter().copied().collect();
    Ok(Some(RoleDiff {
        template_key: template.key.to_string(),
        added: current.difference(&shipped).copied().collect(),
        removed: shipped.difference(&current).copied().collect(),
    }))
}

pub(crate) fn human_user_exists(db: &Db) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user WHERE id <> ?1)",
        [SYSTEM_USER_ID],
        |row| row.get(0),
    )
}

pub(crate) fn role_for_template(db: &Db, template_key: &str) -> rusqlite::Result<Option<Role>> {
    db.conn()
        .query_row(
            "SELECT id, assignable_by_manager FROM role WHERE template_key = ?1",
            [template_key],
            |row| {
                Ok(Role {
                    id: row.get(0)?,
                    assignable_by_manager: row.get(1)?,
                })
            },
        )
        .optional()
}

pub(crate) fn grant_role(
    db: &Db,
    actor_id: &str,
    user_id: &str,
    role: &Role,
    office_id: Option<&str>,
) -> Result<String, CommandError> {
    if !role.assignable_by_manager
        || role_permissions(db, &role.id)?.contains(&Permission::SecurityAdmin)
    {
        commands::require_permission(db, actor_id, &ADMINISTER_SECURITY)?;
    }
    let id = insert_assignment(db, user_id, role, office_id)?;
    require_no_unacknowledged_conflicts(db, &[user_id.to_string()])?;
    Ok(id)
}

pub(crate) fn insert_assignment(
    db: &Db,
    user_id: &str,
    role: &Role,
    office_id: Option<&str>,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            user_id,
            role.id,
            office_id,
            SqlDate(local_time::the_practice_today(db)?)
        ],
    )?;
    Ok(id)
}

fn role_by_id(db: &Db, role_id: &str) -> rusqlite::Result<Option<Role>> {
    db.conn()
        .query_row(
            "SELECT id, assignable_by_manager FROM role WHERE id = ?1",
            [role_id],
            |row| {
                Ok(Role {
                    id: row.get(0)?,
                    assignable_by_manager: row.get(1)?,
                })
            },
        )
        .optional()
}

fn undo_context(
    db: &Db,
    open: Option<&deactivation::OpenEpisode>,
    actor_id: &str,
) -> Result<DeactivationCtx, CommandError> {
    let Some(open) = open else {
        return Ok(DeactivationCtx::IGNORED);
    };
    if open.deactivated_by != actor_id {
        return Ok(DeactivationCtx {
            actor_is_deactivator: false,
            on_deactivation_practice_day: false,
        });
    }
    Ok(DeactivationCtx {
        actor_is_deactivator: true,
        on_deactivation_practice_day: local_time::the_practice_date_at(db, open.deactivated_at)?
            == local_time::the_practice_today(db)?,
    })
}

fn close_deactivation(
    db: &Db,
    deactivation_id: &str,
    actor_id: &str,
    command_id: &str,
    closure: DeactivationClosure,
) -> rusqlite::Result<()> {
    let changed = db.conn().execute(
        &format!(
            "UPDATE user_deactivation \
             SET reactivated_at = ?1, reactivated_by = ?2, reactivation_command_id = ?3, \
                 closed_by = ?4 \
             WHERE id = ?5 AND {}",
            deactivation::OPEN_EPISODE
        ),
        params![
            SqlInstant(db.now_utc()),
            actor_id,
            command_id,
            closure.as_str(),
            deactivation_id
        ],
    )?;
    if changed != 1 {
        return Err(deactivation::inconsistent(
            "deactivation episode was not closed",
        ));
    }
    Ok(())
}

fn load_assignment(db: &Db, assignment_id: &str) -> rusqlite::Result<Option<Assignment>> {
    db.conn()
        .query_row(
            "SELECT user_role.user_id, role.assignable_by_manager, user_role.effective_to \
             FROM user_role JOIN role ON role.id = user_role.role_id WHERE user_role.id = ?1",
            [assignment_id],
            |row| {
                Ok(Assignment {
                    user_id: row.get(0)?,
                    assignable_by_manager: row.get(1)?,
                    effective_to: row.get(2)?,
                })
            },
        )
        .optional()
}

fn require_role_holder(db: &Db, user_id: &str) -> Result<(), AccessError> {
    if user_id == SYSTEM_USER_ID {
        return Err(AccessError::SystemUser);
    }
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user WHERE id = ?1)",
        [user_id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(AccessError::UnknownUser);
    }
    Ok(())
}

fn require_reach_over(db: &Db, actor_id: &str, user_id: &str) -> Result<(), CommandError> {
    if credentials::holds_protected_access(db, user_id)? {
        commands::require_permission(db, actor_id, &ADMINISTER_SECURITY)?;
    }
    Ok(())
}

fn require_reason(reason: &str, too_short: AccessError) -> Result<(), AccessError> {
    if reason.trim().chars().count() < MIN_REASON_CHARS {
        return Err(too_short);
    }
    Ok(())
}

fn record_sole_admin_window(
    db: &Db,
    command_id: &str,
    actor_id: &str,
    removed_user_id: &str,
    holders_before: &[String],
) -> rusqlite::Result<()> {
    let both_held = removed_user_id != actor_id
        && holders_before.iter().any(|holder| holder == actor_id)
        && holders_before
            .iter()
            .any(|holder| holder == removed_user_id);
    if !both_held || security_admin_holders(db)? != [actor_id] {
        return Ok(());
    }
    db.conn().execute(
        "INSERT INTO sole_admin_window (removal_command_id, actor_id, removed_user_id) \
         VALUES (?1, ?2, ?3)",
        params![command_id, actor_id, removed_user_id],
    )?;
    Ok(())
}

fn allow_self_edit(
    db: &Db,
    request: &CommandRequest,
    command_id: &str,
    user_id: &str,
) -> Result<(), AccessError> {
    if request.user_id != user_id {
        return Ok(());
    }
    if security_admin_holders(db)? != [request.user_id] {
        return Err(AccessError::SelfEdit);
    }
    db.conn().execute(
        "INSERT OR IGNORE INTO access_self_edit (command_id) VALUES (?1)",
        [command_id],
    )?;
    Ok(())
}

fn keeping_a_security_admin<T>(
    db: &Db,
    change: impl FnOnce(&Db) -> rusqlite::Result<T>,
) -> Result<T, AccessError> {
    let had_one = !security_admin_holders(db)?.is_empty();
    let changed = change(db)?;
    if had_one && security_admin_holders(db)?.is_empty() {
        return Err(AccessError::LastSecurityAdmin);
    }
    Ok(changed)
}

fn replace_permissions(db: &Db, role_id: &str, permissions: &[Permission]) -> rusqlite::Result<()> {
    db.conn()
        .execute("DELETE FROM role_permission WHERE role_id = ?1", [role_id])?;
    let distinct: BTreeSet<Permission> = permissions.iter().copied().collect();
    for permission in distinct {
        db.conn().execute(
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            params![role_id, permission.as_str()],
        )?;
    }
    Ok(())
}

fn is_acknowledged(db: &Db, acknowledgement: &ConflictAcknowledgement) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM conflict_acknowledgement \
                        WHERE user_id = ?1 AND collects = ?2 AND controls = ?3)",
        params![
            acknowledgement.user_id,
            acknowledgement.collects.as_str(),
            acknowledgement.controls.as_str(),
        ],
        |row| row.get(0),
    )
}

pub(crate) fn security_admin_holders(db: &Db) -> rusqlite::Result<Vec<String>> {
    users_holding(db, |db, user_id| {
        permissions::permits(db, user_id, &ADMINISTER_SECURITY)
    })
}

pub(crate) fn users_who_would_hold_security_admin(db: &Db) -> rusqlite::Result<Vec<String>> {
    users_holding(db, |db, user_id| {
        permissions::would_permit(db, user_id, &ADMINISTER_SECURITY)
    })
}

fn users_holding(
    db: &Db,
    holds: impl Fn(&Db, &str) -> rusqlite::Result<bool>,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM user WHERE id <> ?1 ORDER BY id")?;
    let users = statement
        .query_map([SYSTEM_USER_ID], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut holders = Vec::new();
    for user_id in users {
        if holds(db, &user_id)? {
            holders.push(user_id);
        }
    }
    Ok(holders)
}

fn current_holders(db: &Db, role_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT user_id FROM user_role \
         WHERE role_id = ?1 AND effective_from <= ?2 \
           AND (effective_to IS NULL OR ?2 < effective_to) \
         ORDER BY user_id",
    )?;
    statement
        .query_map(
            params![role_id, SqlDate(local_time::the_practice_today(db)?)],
            |row| row.get(0),
        )?
        .collect()
}

fn role_permissions(db: &Db, role_id: &str) -> rusqlite::Result<BTreeSet<Permission>> {
    let mut statement = db
        .conn()
        .prepare("SELECT permission FROM role_permission WHERE role_id = ?1")?;
    statement.query_map([role_id], |row| row.get(0))?.collect()
}

fn require_no_unacknowledged_conflicts(db: &Db, user_ids: &[String]) -> Result<(), AccessError> {
    let mut conflicts = Vec::new();
    for user_id in user_ids {
        conflicts.extend(unacknowledged_conflicts(db, user_id)?);
    }
    if conflicts.is_empty() {
        return Ok(());
    }
    Err(AccessError::UnacknowledgedConflicts(conflicts))
}

fn unacknowledged_conflicts(db: &Db, user_id: &str) -> rusqlite::Result<Vec<Conflict>> {
    let held = permissions::would_hold_at_any_office(db, user_id)?;
    let acknowledged = acknowledged_pairs(db, user_id)?;
    let mut conflicts = Vec::new();
    for collects in COLLECTING {
        for controls in CONTROLLING {
            if held.contains(&collects)
                && held.contains(&controls)
                && !acknowledged.contains(&(collects, controls))
            {
                conflicts.push(Conflict {
                    user_id: user_id.to_string(),
                    collects,
                    controls,
                });
            }
        }
    }
    Ok(conflicts)
}

fn acknowledged_pairs(
    db: &Db,
    user_id: &str,
) -> rusqlite::Result<BTreeSet<(Permission, Permission)>> {
    let mut statement = db
        .conn()
        .prepare("SELECT collects, controls FROM conflict_acknowledgement WHERE user_id = ?1")?;
    statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_user(
        allowed_actions: Vec<DeactivationEvent>,
        can_clear_second_factor: bool,
    ) -> ListedUser {
        ListedUser {
            id: "u1".to_string(),
            name: "Dr. Patel".to_string(),
            login: Some("patel".to_string()),
            state: DeactivationState::Active,
            allowed_actions,
            can_clear_second_factor,
        }
    }

    #[test]
    fn user_actions_appends_clear_second_factor_only_when_eligible() {
        let without = sample_user(vec![DeactivationEvent::Deactivate], false);
        assert_eq!(without.user_actions(), vec![UserAction::Deactivate]);

        let with = sample_user(
            vec![DeactivationEvent::Undo, DeactivationEvent::Reactivate],
            true,
        );
        assert_eq!(
            with.user_actions(),
            vec![
                UserAction::Undo,
                UserAction::Reactivate,
                UserAction::ClearSecondFactor,
            ]
        );
    }

    #[test]
    fn user_actions_can_offer_only_clear_second_factor() {
        let only_clear = sample_user(Vec::new(), true);
        assert_eq!(
            only_clear.user_actions(),
            vec![UserAction::ClearSecondFactor]
        );
    }
}
