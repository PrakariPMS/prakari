use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};

const RECORD_VERIFICATION: &str = "record_verification";
const VERIFICATION_TABLE: &str = "coverage_verification";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationOutcome {
    BenefitsConfirmed,
    BenefitsNotConfirmed,
    Terminated,
}

impl VerificationOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            VerificationOutcome::BenefitsConfirmed => "benefits_confirmed",
            VerificationOutcome::BenefitsNotConfirmed => "benefits_not_confirmed",
            VerificationOutcome::Terminated => "terminated",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            VerificationOutcome::BenefitsConfirmed,
            VerificationOutcome::BenefitsNotConfirmed,
            VerificationOutcome::Terminated,
        ]
        .into_iter()
        .find(|outcome| outcome.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationSource {
    Phone,
    Portal,
}

impl VerificationSource {
    pub fn as_str(self) -> &'static str {
        match self {
            VerificationSource::Phone => "phone",
            VerificationSource::Portal => "portal",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [VerificationSource::Phone, VerificationSource::Portal]
            .into_iter()
            .find(|source| source.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewVerification<'a> {
    pub patient_id: &'a str,
    pub coverage_id: &'a str,
    pub outcome: VerificationOutcome,
    pub verified_on: NaiveDate,
    pub terminated_on: Option<NaiveDate>,
    pub source: VerificationSource,
    pub reference: Option<&'a str>,
    pub annual_max_remaining_cents: Option<i64>,
    pub deductible_remaining_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationView {
    pub verification_id: String,
    pub outcome: VerificationOutcome,
    pub verified_on: NaiveDate,
    pub terminated_on: Option<NaiveDate>,
    pub source: VerificationSource,
    pub reference: Option<String>,
    pub annual_max_remaining_cents: Option<i64>,
    pub deductible_remaining_cents: Option<i64>,
    pub recorded_at: String,
}

#[derive(Debug)]
pub enum VerificationError {
    UnknownPatient,
    UnknownCoverage,
    DatedAfterToday,
    CoverageNotInForce,
    TerminationDateRequired,
    TerminationDateNotAllowed,
    TerminatedBeforeStart,
    NegativeRemaining,
    RemainingNeedsConfirmedBenefits,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for VerificationError {
    fn from(failure: rusqlite::Error) -> Self {
        VerificationError::Database(failure)
    }
}

impl From<ZoneError> for VerificationError {
    fn from(failure: ZoneError) -> Self {
        VerificationError::Zone(failure)
    }
}

impl From<VerificationError> for CommandError {
    fn from(failure: VerificationError) -> Self {
        match failure {
            VerificationError::Database(failure) => CommandError::Database(failure),
            VerificationError::Zone(failure) => failure.into(),
            other => CommandError::Verification(other),
        }
    }
}

struct Subject {
    chart_id: String,
    office_id: String,
}

struct HeldCoverage {
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
}

pub fn record_verification(
    db: &Db,
    request: &CommandRequest,
    verification: &NewVerification,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        RECORD_VERIFICATION,
        request,
        EDIT,
        Some(verification.patient_id),
        |db, command| record(db, request, verification, command.id()),
    )
}

fn record(
    db: &Db,
    request: &CommandRequest,
    verification: &NewVerification,
    command_id: &str,
) -> Result<String, VerificationError> {
    let subject =
        subject_of(db, verification.patient_id)?.ok_or(VerificationError::UnknownPatient)?;
    let today = local_time::local_today(db, &subject.office_id)?;
    let held = coverage_on_chart(db, &subject.chart_id, verification.coverage_id)?
        .ok_or(VerificationError::UnknownCoverage)?;
    if verification.verified_on > today {
        return Err(VerificationError::DatedAfterToday);
    }
    if !verifiable_on(&held, verification.verified_on, today) {
        return Err(VerificationError::CoverageNotInForce);
    }
    let terminated_on = termination(verification, held.effective_from)?;
    remaining_figures(verification)?;
    if let Some(terminated_on) = terminated_on {
        end_on_the_day_after(db, verification.coverage_id, terminated_on)?;
    }
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO coverage_verification \
         (id, position, chart_id, coverage_id, outcome, verified_on, terminated_on, source, \
          reference, annual_max_remaining_cents, deductible_remaining_cents, recorded_at, \
          command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM coverage_verification), ?2, ?3, \
                 ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            subject.chart_id,
            verification.coverage_id,
            verification.outcome.as_str(),
            SqlDate(verification.verified_on),
            terminated_on.map(SqlDate),
            verification.source.as_str(),
            reference_text(verification.reference),
            verification.annual_max_remaining_cents,
            verification.deductible_remaining_cents,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_VERIFICATION,
        VERIFICATION_TABLE,
        &id,
        Some(verification.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn termination(
    verification: &NewVerification,
    effective_from: NaiveDate,
) -> Result<Option<NaiveDate>, VerificationError> {
    match (verification.outcome, verification.terminated_on) {
        (VerificationOutcome::Terminated, None) => Err(VerificationError::TerminationDateRequired),
        (VerificationOutcome::Terminated, Some(terminated_on))
            if terminated_on < effective_from =>
        {
            Err(VerificationError::TerminatedBeforeStart)
        }
        (VerificationOutcome::Terminated, Some(terminated_on)) => Ok(Some(terminated_on)),
        (_, Some(_)) => Err(VerificationError::TerminationDateNotAllowed),
        (_, None) => Ok(None),
    }
}

fn remaining_figures(verification: &NewVerification) -> Result<(), VerificationError> {
    let figures = [
        verification.annual_max_remaining_cents,
        verification.deductible_remaining_cents,
    ];
    if figures.iter().flatten().any(|cents| *cents < 0) {
        return Err(VerificationError::NegativeRemaining);
    }
    let confirmed = verification.outcome == VerificationOutcome::BenefitsConfirmed;
    if !confirmed && figures.iter().any(Option::is_some) {
        return Err(VerificationError::RemainingNeedsConfirmedBenefits);
    }
    Ok(())
}

fn reference_text(reference: Option<&str>) -> Option<&str> {
    reference.filter(|text| !text.is_empty())
}

fn verifiable_on(held: &HeldCoverage, verified_on: NaiveDate, today: NaiveDate) -> bool {
    if held.effective_to.is_some_and(|end| verified_on >= end) {
        return false;
    }
    held.effective_from <= verified_on || held.effective_from > today
}

fn end_on_the_day_after(
    db: &Db,
    coverage_id: &str,
    terminated_on: NaiveDate,
) -> Result<(), VerificationError> {
    db.conn().execute(
        "UPDATE coverage SET effective_to = date(?1, '+1 day') \
         WHERE id = ?2 AND (effective_to IS NULL OR effective_to > date(?1, '+1 day'))",
        params![SqlDate(terminated_on), coverage_id],
    )?;
    Ok(())
}

fn subject_of(db: &Db, patient_id: &str) -> rusqlite::Result<Option<Subject>> {
    let Some(chart_id) = lists::office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| {
                Ok(Subject {
                    chart_id: chart_id.clone(),
                    office_id: row.get(0)?,
                })
            },
        )
        .optional()
}

fn coverage_on_chart(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
) -> rusqlite::Result<Option<HeldCoverage>> {
    db.conn()
        .query_row(
            "SELECT effective_from, effective_to FROM coverage WHERE id = ?1 AND chart_id = ?2",
            [coverage_id, chart_id],
            |row| {
                Ok(HeldCoverage {
                    effective_from: row.get::<_, SqlDate>(0)?.0,
                    effective_to: row.get::<_, Option<SqlDate>>(1)?.map(|date| date.0),
                })
            },
        )
        .optional()
}

pub(crate) fn verifications_of(
    db: &Db,
    coverage_id: &str,
) -> rusqlite::Result<Vec<VerificationView>> {
    let mut statement = db.conn().prepare(
        "SELECT id, outcome, verified_on, terminated_on, source, reference, recorded_at, \
                annual_max_remaining_cents, deductible_remaining_cents \
         FROM coverage_verification WHERE coverage_id = ?1 ORDER BY position DESC",
    )?;
    statement
        .query_map([coverage_id], |row| {
            let outcome: String = row.get(1)?;
            let source: String = row.get(4)?;
            Ok(VerificationView {
                verification_id: row.get(0)?,
                outcome: VerificationOutcome::parse(&outcome)
                    .ok_or(rusqlite::Error::InvalidQuery)?,
                verified_on: row.get::<_, SqlDate>(2)?.0,
                terminated_on: row.get::<_, Option<SqlDate>>(3)?.map(|date| date.0),
                source: VerificationSource::parse(&source).ok_or(rusqlite::Error::InvalidQuery)?,
                reference: row.get(5)?,
                recorded_at: row.get(6)?,
                annual_max_remaining_cents: row.get(7)?,
                deductible_remaining_cents: row.get(8)?,
            })
        })?
        .collect()
}

pub(crate) fn latest_verification_of(
    db: &Db,
    coverage_id: &str,
) -> rusqlite::Result<Option<(NaiveDate, VerificationOutcome)>> {
    db.conn()
        .query_row(
            "SELECT verified_on, outcome FROM coverage_verification \
             WHERE coverage_id = ?1 ORDER BY position DESC LIMIT 1",
            [coverage_id],
            |row| {
                let outcome: String = row.get(1)?;
                Ok((
                    row.get::<_, SqlDate>(0)?.0,
                    VerificationOutcome::parse(&outcome).ok_or(rusqlite::Error::InvalidQuery)?,
                ))
            },
        )
        .optional()
}
