use std::collections::BTreeSet;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::availability;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlInstant;
use crate::db::{Db, SYSTEM_USER_ID};
use crate::ids::new_ulid;
use crate::lifecycle::{closed_list, closed_list_or_null};
use crate::local_time::{self, ZoneError};
use crate::patients;
use crate::permissions::{self, Access, Permission};

pub const WINDOW_HOURS: i64 = 2;
pub const MIN_NOTE_CHARS: usize = 10;
pub const REVIEW_OPEN_DAYS: usize = 3;
pub const WINDOW_PERMISSIONS: [Permission; 4] = [
    Permission::ChartView,
    Permission::NoteView,
    Permission::ScheduleView,
    Permission::PatientView,
];

const REVIEW_STATE: &str = "review state";
const REVIEW_OUTCOME: &str = "review outcome";
const OPEN_BREAKGLASS: &str = "open_breakglass";
const REVIEW_BREAKGLASS: &str = "review_breakglass";
const UNDO_BREAKGLASS_REVIEW: &str = "undo_breakglass_review";
const MY_NOTIFICATIONS: &str = "my_notifications";
const PENDING_BREAKGLASS_REVIEWS: &str = "pending_breakglass_reviews";
const OVERDUE_BREAKGLASS_REVIEWS: &str = "overdue_breakglass_reviews";
const BREAKGLASS_USE_TABLE: &str = "breakglass_use";
const USE_BREAKGLASS: Access = Access {
    permission: Permission::BreakglassUse,
    office_id: None,
};
const REVIEW_BREAKGLASS_USES: Access = Access {
    permission: Permission::BreakglassReview,
    office_id: None,
};
const VIEW_AUDIT: Access = Access {
    permission: Permission::SecurityAuditView,
    office_id: None,
};
const UNREVIEWED_USES: &str = "SELECT glass.id, glass.user_id, glass.patient_id, glass.reason_code, glass.note, \
            glass.started_at, glass.expires_at, patient.home_office_id, \
            staff.name, person.first_name, person.last_name \
     FROM breakglass_use glass JOIN patient ON patient.id = glass.patient_id \
     JOIN person ON person.id = patient.person_id JOIN user staff ON staff.id = glass.user_id \
     WHERE glass.review_state = ?1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasonCode {
    PatientOnPhone,
    CoveringColleague,
    EmergencyCare,
    RecordsRequest,
    Other,
}

impl ReasonCode {
    pub const ALL: [ReasonCode; 5] = [
        ReasonCode::PatientOnPhone,
        ReasonCode::CoveringColleague,
        ReasonCode::EmergencyCare,
        ReasonCode::RecordsRequest,
        ReasonCode::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReasonCode::PatientOnPhone => "patient_on_phone",
            ReasonCode::CoveringColleague => "covering_colleague",
            ReasonCode::EmergencyCare => "emergency_care",
            ReasonCode::RecordsRequest => "records_request",
            ReasonCode::Other => "other",
        }
    }

    pub fn parse(text: &str) -> Option<ReasonCode> {
        ReasonCode::ALL
            .into_iter()
            .find(|code| code.as_str() == text)
    }
}

impl FromSql for ReasonCode {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        ReasonCode::parse(text).ok_or_else(|| {
            FromSqlError::Other(format!("reason code outside the closed list: {text}").into())
        })
    }
}

pub use prakari_rules::breakglass_lifecycle::{
    ReviewCtx, ReviewEvent, ReviewOutcome, ReviewRefusal, ReviewState, allowed_actions, replay,
    transition,
};

pub fn window_open_at(
    started_at: NaiveDateTime,
    expires_at: NaiveDateTime,
    at: NaiveDateTime,
) -> bool {
    started_at <= at && at < expires_at
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
    BreakglassUse,
    IntegrationFailure,
}

impl NotificationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NotificationKind::BreakglassUse => "breakglass_use",
            NotificationKind::IntegrationFailure => "integration_failure",
        }
    }
}

impl FromSql for NotificationKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "breakglass_use" => Ok(NotificationKind::BreakglassUse),
            "integration_failure" => Ok(NotificationKind::IntegrationFailure),
            other => Err(FromSqlError::Other(
                format!("notification kind outside the closed list: {other}").into(),
            )),
        }
    }
}

#[derive(Debug)]
pub enum BreakglassError {
    UnknownPatient,
    UnknownReasonCode(String),
    NoteTooShort,
    UnknownUse,
    OwnUse,
    AlreadyReviewed,
    NotReviewed,
    NotTheReviewer,
    ReviewNotToday,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for BreakglassError {
    fn from(failure: rusqlite::Error) -> Self {
        BreakglassError::Database(failure)
    }
}

impl From<ZoneError> for BreakglassError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => BreakglassError::Database(failure),
            other => BreakglassError::Zone(other),
        }
    }
}

impl From<ReviewRefusal> for BreakglassError {
    fn from(refusal: ReviewRefusal) -> Self {
        match refusal {
            ReviewRefusal::OwnUse => BreakglassError::OwnUse,
            ReviewRefusal::AlreadyReviewed => BreakglassError::AlreadyReviewed,
            ReviewRefusal::NotReviewed => BreakglassError::NotReviewed,
            ReviewRefusal::NotTheReviewer => BreakglassError::NotTheReviewer,
            ReviewRefusal::ReviewNotToday => BreakglassError::ReviewNotToday,
        }
    }
}

impl From<BreakglassError> for CommandError {
    fn from(failure: BreakglassError) -> Self {
        match failure {
            BreakglassError::Database(failure) => CommandError::Database(failure),
            BreakglassError::Zone(failure) => CommandError::Zone(failure),
            other => CommandError::Breakglass(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewBreakglassUse<'a> {
    pub patient_id: &'a str,
    pub reason_code: &'a str,
    pub note: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseReview<'a> {
    pub use_id: &'a str,
    pub outcome: ReviewOutcome,
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakglassUse {
    pub id: String,
    pub user_id: String,
    pub patient_id: String,
    pub reason_code: ReasonCode,
    pub note: String,
    pub started_at: NaiveDateTime,
    pub expires_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReview {
    pub found: BreakglassUse,
    pub user_name: String,
    pub patient_name: String,
    pub overdue: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewCounts {
    pub pending: i64,
    pub overdue: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: i64,
    pub kind: NotificationKind,
    pub breakglass_use_id: Option<String>,
    pub created_at: NaiveDateTime,
    pub read_at: Option<NaiveDateTime>,
}

struct UseUnderReview {
    user_id: String,
    patient_id: String,
    home_office_id: String,
    review: Option<RecordedReview>,
}

struct RecordedReview {
    reviewer_id: String,
    reviewed_at: NaiveDateTime,
    outcome: ReviewOutcome,
    note: Option<String>,
    command_id: String,
}

pub(crate) struct WindowSpan {
    pub user_id: String,
    pub patient_id: String,
    pub started_at: NaiveDateTime,
    pub expires_at: NaiveDateTime,
}

struct UnreviewedUse {
    found: BreakglassUse,
    home_office_id: String,
    user_name: String,
    patient_name: String,
}

pub fn can_open_breakglass(db: &Db, user_id: &str) -> rusqlite::Result<bool> {
    permissions::permits(db, user_id, &USE_BREAKGLASS)
}

pub fn open_breakglass(
    db: &Db,
    request: &CommandRequest,
    opening: &NewBreakglassUse,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        OPEN_BREAKGLASS,
        request,
        USE_BREAKGLASS,
        Some(opening.patient_id),
        |db, command_id| -> Result<String, CommandError> {
            let reason = ReasonCode::parse(opening.reason_code).ok_or_else(|| {
                BreakglassError::UnknownReasonCode(opening.reason_code.to_string())
            })?;
            if opening.note.trim().chars().count() < MIN_NOTE_CHARS {
                return Err(BreakglassError::NoteTooShort.into());
            }
            if !patient_exists(db, opening.patient_id)? {
                return Err(BreakglassError::UnknownPatient.into());
            }
            let started_at = db.now_utc();
            let use_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO breakglass_use \
                 (id, position, user_id, patient_id, reason_code, note, started_at, expires_at, command_id) \
                 VALUES (?8, (SELECT COALESCE(MAX(position), 0) + 1 FROM breakglass_use), ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    request.user_id,
                    opening.patient_id,
                    reason.as_str(),
                    opening.note,
                    SqlInstant(started_at),
                    SqlInstant(started_at + Duration::hours(WINDOW_HOURS)),
                    command_id.id(),
                    &use_id,
                ],
            )?;
            notify_reviewers(db, request.user_id, &use_id)?;
            let id = use_id;
            commands::audit_success(
                db,
                request,
                OPEN_BREAKGLASS,
                BREAKGLASS_USE_TABLE,
                &id,
                Some(opening.patient_id),
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn review_breakglass(
    db: &Db,
    request: &CommandRequest,
    review: &UseReview,
) -> Result<String, CommandError> {
    let patient_id = patient_of_use(db, review.use_id)?;
    commands::run_refusable(
        db,
        REVIEW_BREAKGLASS,
        request,
        REVIEW_BREAKGLASS_USES,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            let under_review =
                use_under_review(db, review.use_id)?.ok_or(BreakglassError::UnknownUse)?;
            let event = ReviewEvent::Review(review.outcome);
            let ctx = ReviewCtx {
                actor_is_subject: under_review.user_id == request.user_id,
                actor_is_reviewer: false,
                on_review_day: false,
            };
            require_review_consistent(db, review.use_id)?;
            let state = stored_review_state(db, review.use_id)?
                .ok_or_else(|| inconsistent("breakglass use is missing"))?;
            transition(state, event, &ctx).map_err(BreakglassError::from)?;
            let patient_id = under_review.patient_id;
            project_review(db, review.use_id, event, &ctx, |db, next| {
                record_review(
                    db,
                    review.use_id,
                    request.user_id,
                    review.outcome,
                    review.note,
                    command_id.id(),
                    next,
                )
            })?;
            let id = review.use_id.to_string();
            commands::audit_success(
                db,
                request,
                REVIEW_BREAKGLASS,
                BREAKGLASS_USE_TABLE,
                &id,
                Some(&patient_id),
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn undo_breakglass_review(
    db: &Db,
    request: &CommandRequest,
    use_id: &str,
) -> Result<String, CommandError> {
    let patient_id = patient_of_use(db, use_id)?;
    commands::run_refusable(
        db,
        UNDO_BREAKGLASS_REVIEW,
        request,
        REVIEW_BREAKGLASS_USES,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            let under_review = use_under_review(db, use_id)?.ok_or(BreakglassError::UnknownUse)?;
            let (actor_is_reviewer, on_review_day) =
                review_undo_facts(db, &under_review, request.user_id)?;
            let ctx = ReviewCtx {
                actor_is_subject: under_review.user_id == request.user_id,
                actor_is_reviewer,
                on_review_day,
            };
            require_review_consistent(db, use_id)?;
            let state = stored_review_state(db, use_id)?
                .ok_or_else(|| inconsistent("breakglass use is missing"))?;
            transition(state, ReviewEvent::Undo, &ctx).map_err(BreakglassError::from)?;
            let recorded = under_review
                .review
                .ok_or_else(|| inconsistent("breakglass review was not recorded"))?;
            let patient_id = under_review.patient_id;
            project_review(db, use_id, ReviewEvent::Undo, &ctx, |db, next| {
                clear_review(db, use_id, &recorded, command_id.id(), next)
            })?;
            let id = use_id.to_string();
            commands::audit_success(
                db,
                request,
                UNDO_BREAKGLASS_REVIEW,
                BREAKGLASS_USE_TABLE,
                &id,
                Some(&patient_id),
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn my_notifications(db: &Db, reader: &Reader) -> Result<Vec<Notification>, CommandError> {
    commands::read(
        db,
        reader,
        MY_NOTIFICATIONS,
        REVIEW_BREAKGLASS_USES,
        ReadTarget::Query,
        |db| notifications_for(db, reader.user_id),
    )
}

pub fn pending_breakglass_reviews(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<PendingReview>, CommandError> {
    commands::read(
        db,
        reader,
        PENDING_BREAKGLASS_REVIEWS,
        REVIEW_BREAKGLASS_USES,
        ReadTarget::Query,
        |db| pending_reviews_of_others(db, reader.user_id),
    )
}

pub fn pending_review_counts(db: &Db, user_id: &str) -> Result<ReviewCounts, ZoneError> {
    if !permissions::permits(db, user_id, &REVIEW_BREAKGLASS_USES)? {
        return Ok(ReviewCounts {
            pending: 0,
            overdue: 0,
        });
    }
    let pending = pending_reviews_of_others(db, user_id)?;
    Ok(ReviewCounts {
        pending: pending.len() as i64,
        overdue: pending.iter().filter(|review| review.overdue).count() as i64,
    })
}

fn pending_reviews_of_others(db: &Db, user_id: &str) -> Result<Vec<PendingReview>, ZoneError> {
    let mut pending = Vec::new();
    for unreviewed in unreviewed_uses(db)? {
        if unreviewed.found.user_id == user_id {
            continue;
        }
        let overdue = is_overdue(db, &unreviewed)?;
        pending.push(PendingReview {
            found: unreviewed.found,
            user_name: unreviewed.user_name,
            patient_name: unreviewed.patient_name,
            overdue,
        });
    }
    Ok(pending)
}

pub fn overdue_breakglass_reviews(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<BreakglassUse>, CommandError> {
    commands::read(
        db,
        reader,
        OVERDUE_BREAKGLASS_REVIEWS,
        VIEW_AUDIT,
        ReadTarget::Query,
        |db| -> Result<Vec<BreakglassUse>, ZoneError> {
            let mut overdue = Vec::new();
            for unreviewed in unreviewed_uses(db)? {
                if is_overdue(db, &unreviewed)? {
                    overdue.push(unreviewed.found);
                }
            }
            Ok(overdue)
        },
    )
}

pub(crate) fn window_open(db: &Db, user_id: &str, patient_id: &str) -> rusqlite::Result<bool> {
    let now = db.now_utc();
    let mut statement = db.conn().prepare(
        "SELECT started_at, expires_at FROM breakglass_use \
         WHERE user_id = ?1 AND patient_id = ?2",
    )?;
    let open = statement
        .query_map(params![user_id, patient_id], |row| {
            Ok((
                row.get::<_, SqlInstant>(0)?.0,
                row.get::<_, SqlInstant>(1)?.0,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .any(|(started_at, expires_at)| window_open_at(started_at, expires_at, now));
    Ok(open && can_open_breakglass(db, user_id)?)
}

pub(crate) fn window_grants(permission: Permission) -> bool {
    permissions::satisfied_by(permission, &WINDOW_PERMISSIONS)
}

pub fn use_expires_at(
    db: &Db,
    reader: &Reader,
    use_id: &str,
) -> Result<Option<NaiveDateTime>, CommandError> {
    commands::read(
        db,
        reader,
        "use_expires_at",
        USE_BREAKGLASS,
        ReadTarget::Query,
        |db| {
            db.conn()
                .query_row(
                    "SELECT expires_at FROM breakglass_use WHERE id = ?1",
                    [use_id],
                    |row| Ok(row.get::<_, SqlInstant>(0)?.0),
                )
                .optional()
        },
    )
}

pub fn open_window_patients(db: &Db, reader: &Reader) -> Result<Vec<String>, CommandError> {
    if !can_open_breakglass(db, reader.user_id)? {
        return Ok(Vec::new());
    }
    Ok(open_window_patient_ids(db, reader.user_id)?)
}

fn open_window_patient_ids(db: &Db, user_id: &str) -> rusqlite::Result<Vec<String>> {
    let now = db.now_utc();
    let mut statement = db.conn().prepare(
        "SELECT patient_id, started_at, expires_at FROM breakglass_use WHERE user_id = ?1",
    )?;
    let rows = statement.query_map(params![user_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, SqlInstant>(1)?.0,
            row.get::<_, SqlInstant>(2)?.0,
        ))
    })?;
    let mut patients = BTreeSet::new();
    for row in rows {
        let (patient_id, started_at, expires_at) = row?;
        if window_open_at(started_at, expires_at, now) {
            patients.insert(patient_id);
        }
    }
    Ok(patients.into_iter().collect())
}

pub fn stored_review_state(db: &Db, use_id: &str) -> rusqlite::Result<Option<ReviewState>> {
    db.conn()
        .query_row(
            "SELECT review_state FROM breakglass_use WHERE id = ?1",
            [use_id],
            |row| closed_list(row, 0, REVIEW_STATE, ReviewState::parse),
        )
        .optional()
}

pub fn review_events(db: &Db, use_id: &str) -> rusqlite::Result<Vec<ReviewEvent>> {
    let mut statement = db.conn().prepare(
        "SELECT outcome FROM breakglass_review_undo WHERE breakglass_use_id = ?1 ORDER BY position",
    )?;
    let mut events = Vec::new();
    let undos = statement.query_map([use_id], |row| {
        closed_list(row, 0, REVIEW_OUTCOME, ReviewOutcome::parse)
    })?;
    for outcome in undos {
        events.push(ReviewEvent::Review(outcome?));
        events.push(ReviewEvent::Undo);
    }
    if let Some(outcome) = current_outcome(db, use_id)? {
        events.push(ReviewEvent::Review(outcome));
    }
    Ok(events)
}

pub(crate) fn window_spans(db: &Db) -> rusqlite::Result<Vec<WindowSpan>> {
    db.conn()
        .prepare("SELECT user_id, patient_id, started_at, expires_at FROM breakglass_use")?
        .query_map([], |row| {
            Ok(WindowSpan {
                user_id: row.get(0)?,
                patient_id: row.get(1)?,
                started_at: row.get::<_, SqlInstant>(2)?.0,
                expires_at: row.get::<_, SqlInstant>(3)?.0,
            })
        })?
        .collect()
}

fn current_outcome(db: &Db, use_id: &str) -> rusqlite::Result<Option<ReviewOutcome>> {
    let outcome = db
        .conn()
        .query_row(
            "SELECT outcome FROM breakglass_use WHERE id = ?1",
            [use_id],
            |row| closed_list_or_null(row, 0, REVIEW_OUTCOME, ReviewOutcome::parse),
        )
        .optional()?;
    Ok(outcome.flatten())
}

fn inconsistent(detail: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
        Some(detail.to_string()),
    )
}

fn require_review_consistent(db: &Db, use_id: &str) -> rusqlite::Result<()> {
    let stored = stored_review_state(db, use_id)?
        .ok_or_else(|| inconsistent("breakglass use is missing"))?;
    let folded = replay(&review_events(db, use_id)?)
        .map_err(|_| inconsistent("breakglass reviews do not replay"))?;
    if stored != folded {
        return Err(inconsistent(
            "breakglass review state does not match replay",
        ));
    }
    Ok(())
}

fn project_review(
    db: &Db,
    use_id: &str,
    event: ReviewEvent,
    ctx: &ReviewCtx,
    append: impl FnOnce(&Db, ReviewState) -> rusqlite::Result<()>,
) -> Result<(), BreakglassError> {
    require_review_consistent(db, use_id)?;
    let stored = stored_review_state(db, use_id)?
        .ok_or_else(|| inconsistent("breakglass use is missing"))?;
    let next = transition(stored, event, ctx).map_err(BreakglassError::from)?;
    append(db, next)?;
    let folded = replay(&review_events(db, use_id)?)
        .map_err(|_| inconsistent("breakglass replay refused the recorded reviews"))?;
    let stored_after = stored_review_state(db, use_id)?
        .ok_or_else(|| inconsistent("breakglass use is missing"))?;
    if folded != next || stored_after != folded {
        return Err(inconsistent("breakglass replay diverged from the transition").into());
    }
    Ok(())
}

fn record_review(
    db: &Db,
    use_id: &str,
    reviewer_id: &str,
    outcome: ReviewOutcome,
    note: Option<&str>,
    command_id: &str,
    next: ReviewState,
) -> rusqlite::Result<()> {
    let changed = db.conn().execute(
        "UPDATE breakglass_use SET reviewer_id = ?1, reviewed_at = ?2, outcome = ?3, \
                                   review_note = ?4, review_command_id = ?5, review_state = ?6 \
         WHERE id = ?7 AND review_state = ?8",
        params![
            reviewer_id,
            SqlInstant(db.now_utc()),
            outcome.as_str(),
            note,
            command_id,
            next.as_str(),
            use_id,
            ReviewState::Unreviewed.as_str(),
        ],
    )?;
    if changed != 1 {
        return Err(inconsistent("breakglass review was not recorded"));
    }
    Ok(())
}

fn review_undo_facts(
    db: &Db,
    under: &UseUnderReview,
    actor_id: &str,
) -> Result<(bool, bool), BreakglassError> {
    let Some(review) = &under.review else {
        return Ok((false, false));
    };
    if review.reviewer_id != actor_id {
        return Ok((false, false));
    }
    let office_id = &under.home_office_id;
    let on_review_day = local_time::local_date_at(db, office_id, review.reviewed_at)?
        == local_time::local_today(db, office_id)?;
    Ok((true, on_review_day))
}

fn patient_exists(db: &Db, patient_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM patient WHERE id = ?1)",
        [patient_id],
        |row| row.get(0),
    )
}

fn notify_reviewers(db: &Db, opened_by: &str, use_id: &str) -> rusqlite::Result<()> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM user WHERE id NOT IN (?1, ?2) ORDER BY id")?;
    let candidates = statement
        .query_map([SYSTEM_USER_ID, opened_by], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for user_id in candidates {
        if permissions::permits(db, &user_id, &REVIEW_BREAKGLASS_USES)? {
            db.conn().execute(
                "INSERT INTO notification (user_id, kind, breakglass_use_id, created_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    user_id,
                    NotificationKind::BreakglassUse.as_str(),
                    use_id,
                    SqlInstant(db.now_utc()),
                ],
            )?;
        }
    }
    Ok(())
}

fn clear_review(
    db: &Db,
    use_id: &str,
    review: &RecordedReview,
    command_id: &str,
    next: ReviewState,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO breakglass_review_undo \
         (id, position, breakglass_use_id, reviewer_id, reviewed_at, outcome, review_note, review_command_id, \
          undone_at, command_id) \
         VALUES (?9, (SELECT COALESCE(MAX(position), 0) + 1 FROM breakglass_review_undo), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            use_id,
            review.reviewer_id,
            SqlInstant(review.reviewed_at),
            review.outcome.as_str(),
            review.note,
            review.command_id,
            SqlInstant(db.now_utc()),
            command_id,
            new_ulid(db)?,
        ],
    )?;
    let changed = db.conn().execute(
        "UPDATE breakglass_use SET reviewer_id = NULL, reviewed_at = NULL, outcome = NULL, \
                                   review_note = NULL, review_command_id = NULL, review_state = ?1 \
         WHERE id = ?2",
        params![next.as_str(), use_id],
    )?;
    if changed != 1 {
        return Err(inconsistent("breakglass review was not cleared"));
    }
    Ok(())
}

fn patient_of_use(db: &Db, use_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient_id FROM breakglass_use WHERE id = ?1",
            [use_id],
            |row| row.get(0),
        )
        .optional()
}

fn use_under_review(db: &Db, use_id: &str) -> rusqlite::Result<Option<UseUnderReview>> {
    db.conn()
        .query_row(
            "SELECT glass.user_id, glass.patient_id, patient.home_office_id, glass.review_state, \
                    glass.reviewer_id, glass.reviewed_at, glass.outcome, glass.review_note, \
                    glass.review_command_id \
             FROM breakglass_use glass JOIN patient ON patient.id = glass.patient_id \
             WHERE glass.id = ?1",
            [use_id],
            |row| {
                let state = closed_list(row, 3, REVIEW_STATE, ReviewState::parse)?;
                let reviewer_id: Option<String> = row.get(4)?;
                let review = match reviewer_id {
                    None => None,
                    Some(reviewer_id) => Some(RecordedReview {
                        reviewer_id,
                        reviewed_at: row.get::<_, SqlInstant>(5)?.0,
                        outcome: closed_list(row, 6, REVIEW_OUTCOME, ReviewOutcome::parse)?,
                        note: row.get(7)?,
                        command_id: row.get(8)?,
                    }),
                };
                if (state == ReviewState::Unreviewed) != review.is_none() {
                    return Err(inconsistent(
                        "breakglass review state does not match its columns",
                    ));
                }
                if let Some(recorded) = &review
                    && state.as_str() != recorded.outcome.as_str()
                {
                    return Err(inconsistent(
                        "breakglass review state does not match its outcome",
                    ));
                }
                Ok(UseUnderReview {
                    user_id: row.get(0)?,
                    patient_id: row.get(1)?,
                    home_office_id: row.get(2)?,
                    review,
                })
            },
        )
        .optional()
}

fn notifications_for(db: &Db, user_id: &str) -> rusqlite::Result<Vec<Notification>> {
    let mut statement = db.conn().prepare(
        "SELECT id, kind, breakglass_use_id, created_at, read_at FROM notification \
         WHERE user_id = ?1 AND kind = ?2 ORDER BY id",
    )?;
    statement
        .query_map(
            params![user_id, NotificationKind::BreakglassUse.as_str()],
            |row| {
                Ok(Notification {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    breakglass_use_id: row.get(2)?,
                    created_at: row.get::<_, SqlInstant>(3)?.0,
                    read_at: row.get::<_, Option<SqlInstant>>(4)?.map(|read| read.0),
                })
            },
        )?
        .collect()
}

fn unreviewed_uses(db: &Db) -> rusqlite::Result<Vec<UnreviewedUse>> {
    let mut statement = db.conn().prepare(&format!(
        "{UNREVIEWED_USES} ORDER BY glass.started_at, glass.position"
    ))?;
    statement
        .query_map([ReviewState::Unreviewed.as_str()], |row| {
            Ok(UnreviewedUse {
                found: BreakglassUse {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    patient_id: row.get(2)?,
                    reason_code: row.get(3)?,
                    note: row.get(4)?,
                    started_at: row.get::<_, SqlInstant>(5)?.0,
                    expires_at: row.get::<_, SqlInstant>(6)?.0,
                },
                home_office_id: row.get(7)?,
                user_name: row.get(8)?,
                patient_name: patients::display_name(
                    &row.get::<_, String>(9)?,
                    &row.get::<_, String>(10)?,
                ),
            })
        })?
        .collect()
}

fn is_overdue(db: &Db, unreviewed: &UnreviewedUse) -> Result<bool, ZoneError> {
    let office_id = &unreviewed.home_office_id;
    let started_on = local_time::local_date_at(db, office_id, unreviewed.found.started_at)?;
    let today = local_time::local_today(db, office_id)?;
    let mut review_days_before_today = 0;
    for day in started_on
        .iter_days()
        .skip(1)
        .take_while(|day| *day < today)
    {
        if is_review_day(db, office_id, day)? {
            review_days_before_today += 1;
        }
        if review_days_before_today >= REVIEW_OPEN_DAYS {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_review_day(db: &Db, office_id: &str, day: NaiveDate) -> Result<bool, ZoneError> {
    Ok(availability::no_rule_in_effect_on(db, office_id, day)?
        || availability::in_service_operatory_ids(db, office_id, day)?.is_empty()
        || availability::office_open_on(db, office_id, day)?)
}
