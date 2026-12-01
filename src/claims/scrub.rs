use super::ClaimError;
use super::ClaimProjection;
use super::REGISTERED_STATUS;
use super::stored::current_payload;
use crate::clinical::AnatomicalTargetInput;
use crate::clinical::is_quadrant_region;
use crate::code_anatomy;
use crate::code_anatomy::CodeAnatomyWarning;
use crate::code_anatomy::TreatmentArea;
use crate::dates::SqlDate;
use crate::dates::date_text;
use crate::db::Db;
use crate::documents::DocumentKind;
use crate::local_time;
use crate::procedure_codes::revision_as_of;
use crate::receipts::ReceiptError;
use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemSeverity {
    Error,
    Warning,
}

impl ProblemSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemCode {
    ToothMissing,
    SurfacesMissing,
    QuadrantMissing,
    AttachmentMissing,
    CodeNotEffective,
    CodeRetired,
    NpiMissing,
    BillingNpiMissing,
    TaxIdMissing,
    MemberIdMissing,
    FilingLimitPassed,
}

impl ProblemCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToothMissing => "tooth_missing",
            Self::SurfacesMissing => "surfaces_missing",
            Self::QuadrantMissing => "quadrant_missing",
            Self::AttachmentMissing => "attachment_missing",
            Self::CodeNotEffective => "code_not_effective",
            Self::CodeRetired => "code_retired",
            Self::NpiMissing => "npi_missing",
            Self::BillingNpiMissing => "billing_npi_missing",
            Self::TaxIdMissing => "tax_id_missing",
            Self::MemberIdMissing => "member_id_missing",
            Self::FilingLimitPassed => "filing_limit_passed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemField {
    Tooth,
    Surfaces,
    Quadrant,
    Attachment,
    Code,
}

impl ProblemField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tooth => "tooth",
            Self::Surfaces => "surfaces",
            Self::Quadrant => "quadrant",
            Self::Attachment => "attachment",
            Self::Code => "code",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: ProblemCode,
    pub severity: ProblemSeverity,
    pub line_number: Option<i64>,
    pub procedure_id: Option<String>,
    pub field: Option<ProblemField>,
    pub message: String,
    pub suggested_codes: Vec<String>,
}

pub(super) struct ScrubLine {
    line_number: i64,
    procedure_id: String,
    procedure_code_id: String,
    pub(super) code: String,
    service_date: NaiveDate,
    office_id: String,
    pub(super) npi: Option<String>,
    numbering_system: Option<String>,
    tooth: Option<String>,
    surfaces: Option<String>,
    region_kind: Option<String>,
    region: Option<String>,
}

impl ScrubLine {
    fn target(&self) -> AnatomicalTargetInput<'_> {
        AnatomicalTargetInput {
            numbering_system: self.numbering_system.as_deref(),
            tooth: self.tooth.as_deref(),
            surfaces: self.surfaces.as_deref(),
            region_kind: self.region_kind.as_deref(),
            region: self.region.as_deref(),
        }
    }

    pub(super) fn problem(
        &self,
        code: ProblemCode,
        field: Option<ProblemField>,
        message: String,
        suggested_codes: Vec<String>,
    ) -> Problem {
        Problem {
            code,
            severity: ProblemSeverity::Error,
            line_number: Some(self.line_number),
            procedure_id: Some(self.procedure_id.clone()),
            field,
            message,
            suggested_codes,
        }
    }
}

pub(super) struct FilingLimit {
    pub(super) days_old: i64,
    pub(super) limit_days: i64,
}

pub(super) fn scrub_lines(db: &Db, payload: &str) -> rusqlite::Result<Vec<ScrubLine>> {
    let mut statement = db.conn().prepare(
        "SELECT line.key + 1, json_extract(line.value, '$.procedure_id'), \
                json_extract(line.value, '$.procedure_code_id'), \
                json_extract(line.value, '$.code'), json_extract(line.value, '$.service_date'), \
                json_extract(line.value, '$.office_id'), json_extract(line.value, '$.npi'), \
                json_extract(line.value, '$.anatomy[0].numbering_system'), \
                json_extract(line.value, '$.anatomy[0].tooth'), \
                json_extract(line.value, '$.anatomy[0].surfaces'), \
                json_extract(line.value, '$.anatomy[0].region_kind'), \
                json_extract(line.value, '$.anatomy[0].region') \
         FROM json_each(?1, '$.lines') line ORDER BY line.key",
    )?;
    statement
        .query_map([payload], |row| {
            let service_date: SqlDate = row.get(4)?;
            Ok(ScrubLine {
                line_number: row.get(0)?,
                procedure_id: row.get(1)?,
                procedure_code_id: row.get(2)?,
                code: row.get(3)?,
                service_date: service_date.0,
                office_id: row.get(5)?,
                npi: row.get(6)?,
                numbering_system: row.get(7)?,
                tooth: row.get(8)?,
                surfaces: row.get(9)?,
                region_kind: row.get(10)?,
                region: row.get(11)?,
            })
        })?
        .collect()
}

fn needs_a_tooth(warning: &CodeAnatomyWarning) -> bool {
    matches!(
        warning,
        CodeAnatomyWarning::ToothTargetMissing
            | CodeAnatomyWarning::TargetNotForTreatmentArea {
                treatment_area: TreatmentArea::Tooth
                    | TreatmentArea::ToothRange
                    | TreatmentArea::Surface
            }
    )
}

fn needs_a_quadrant(
    db: &Db,
    line: &ScrubLine,
    warnings: &[CodeAnatomyWarning],
) -> rusqlite::Result<bool> {
    if warnings.contains(&CodeAnatomyWarning::TargetNotForTreatmentArea {
        treatment_area: TreatmentArea::Quadrant,
    }) {
        return Ok(true);
    }
    if code_anatomy::treatment_area(db, &line.procedure_code_id)? != Some(TreatmentArea::Quadrant) {
        return Ok(false);
    }
    Ok(!(line.region_kind.as_deref() == Some("quadrant")
        && line.region.as_deref().is_some_and(is_quadrant_region)))
}

pub(super) fn anatomy_problems(db: &Db, line: &ScrubLine) -> rusqlite::Result<Vec<Problem>> {
    let warnings = code_anatomy::check(db, &line.procedure_code_id, Some(&line.target()))?;
    let mut problems = Vec::new();
    if warnings.iter().any(needs_a_tooth) {
        problems.push(line.problem(
            ProblemCode::ToothMissing,
            Some(ProblemField::Tooth),
            format!("{} needs a tooth number.", line.code),
            Vec::new(),
        ));
    }
    if warnings.contains(&CodeAnatomyWarning::SurfacesMissing) {
        problems.push(line.problem(
            ProblemCode::SurfacesMissing,
            Some(ProblemField::Surfaces),
            format!("{} needs at least one surface.", line.code),
            Vec::new(),
        ));
    }
    if needs_a_quadrant(db, line, &warnings)? {
        problems.push(line.problem(
            ProblemCode::QuadrantMissing,
            Some(ProblemField::Quadrant),
            format!("{} needs a quadrant.", line.code),
            Vec::new(),
        ));
    }
    Ok(problems)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequiredAttachment {
    PerioOrNarrative,
    Radiograph,
    Narrative,
    PerioChart,
}

impl RequiredAttachment {
    fn parse(stored: &str) -> Option<Self> {
        match stored {
            "perio_or_narrative" => Some(Self::PerioOrNarrative),
            "radiograph" => Some(Self::Radiograph),
            "narrative" => Some(Self::Narrative),
            "perio_chart" => Some(Self::PerioChart),
            _ => None,
        }
    }

    fn satisfied_by(self, kinds: &[String]) -> bool {
        match self {
            Self::PerioOrNarrative => kinds.iter().any(|kind| {
                kind == DocumentKind::PerioChart.as_str()
                    || kind == DocumentKind::Narrative.as_str()
            }),
            Self::Radiograph => kinds
                .iter()
                .any(|kind| kind == DocumentKind::Radiograph.as_str()),
            Self::Narrative => kinds
                .iter()
                .any(|kind| kind == DocumentKind::Narrative.as_str()),
            Self::PerioChart => kinds
                .iter()
                .any(|kind| kind == DocumentKind::PerioChart.as_str()),
        }
    }

    fn phrase(self) -> &'static str {
        match self {
            Self::PerioOrNarrative => "a periodontal chart or narrative attachment",
            Self::Radiograph => "a radiograph attachment",
            Self::Narrative => "a narrative attachment",
            Self::PerioChart => "a periodontal chart attachment",
        }
    }
}

fn attached_document_kinds(db: &Db, payload: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT document.kind \
         FROM json_each(?1, '$.attachments') attachment \
         JOIN document ON document.id = json_extract(attachment.value, '$.document_id') \
         WHERE document.status = ?2",
    )?;
    statement
        .query_map(params![payload, REGISTERED_STATUS], |row| row.get(0))?
        .collect()
}

pub(super) fn attachment_problems(
    db: &Db,
    claim: &ClaimProjection,
    payload: &str,
    lines: &[ScrubLine],
) -> rusqlite::Result<Vec<Problem>> {
    let attached = attached_document_kinds(db, payload)?;
    let carrier: String = db.conn().query_row(
        "SELECT json_extract(?1, '$.coverage.carrier_name')",
        [payload],
        |row| row.get(0),
    )?;
    let mut seen: Vec<(String, RequiredAttachment)> = Vec::new();
    let mut problems = Vec::new();
    for line in lines {
        let required: Option<String> = db
            .conn()
            .query_row(
                "SELECT required_kinds FROM insurance_plan_attachment_rule \
                 WHERE insurance_plan_id = ?1 AND procedure_code_id = ?2",
                params![claim.insurance_plan_id, line.procedure_code_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(rule) = required.as_deref().and_then(RequiredAttachment::parse) else {
            continue;
        };
        if rule.satisfied_by(&attached) {
            continue;
        }
        let key = (line.procedure_code_id.clone(), rule);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        problems.push(Problem {
            code: ProblemCode::AttachmentMissing,
            severity: ProblemSeverity::Error,
            line_number: None,
            procedure_id: None,
            field: Some(ProblemField::Attachment),
            message: format!("{} needs {} for {carrier}.", line.code, rule.phrase()),
            suggested_codes: Vec::new(),
        });
    }
    Ok(problems)
}

pub(super) fn code_problem(db: &Db, line: &ScrubLine) -> rusqlite::Result<Option<Problem>> {
    let date = date_text(line.service_date);
    match revision_as_of(db, &line.procedure_code_id, line.service_date)? {
        None => Ok(Some(line.problem(
            ProblemCode::CodeNotEffective,
            Some(ProblemField::Code),
            format!("{} was not a valid code on {date}.", line.code),
            codes_replaced_by(db, &line.procedure_code_id)?,
        ))),
        Some(revision) if revision.is_retired => Ok(Some(line.problem(
            ProblemCode::CodeRetired,
            Some(ProblemField::Code),
            format!(
                "{} was retired in the {} edition and was not valid on {date}.",
                line.code, revision.edition
            ),
            replacement_codes(db, &line.procedure_code_id)?,
        ))),
        Some(_) => Ok(None),
    }
}

fn codes_replaced_by(db: &Db, replacement_code_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT code.code FROM procedurecode_replacement replacement \
         JOIN procedurecode code ON code.id = replacement.retired_code_id \
         WHERE replacement.replacement_code_id = ?1 ORDER BY code.code",
    )?;
    statement
        .query_map([replacement_code_id], |row| row.get(0))?
        .collect()
}

fn replacement_codes(db: &Db, retired_code_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT code.code FROM procedurecode_replacement replacement \
         JOIN procedurecode code ON code.id = replacement.replacement_code_id \
         WHERE replacement.retired_code_id = ?1 ORDER BY code.code",
    )?;
    statement
        .query_map([retired_code_id], |row| row.get(0))?
        .collect()
}

pub(super) fn identifier_problems(db: &Db, payload: &str) -> rusqlite::Result<Vec<Problem>> {
    let (billing_npi, tax_id, member_id): (Option<String>, Option<String>, Option<String>) =
        db.conn().query_row(
            "SELECT json_extract(?1, '$.billing.billing_npi'), \
                    json_extract(?1, '$.billing.tax_id'), \
                    json_extract(?1, '$.coverage.member_id')",
            [payload],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
    let claim_problem = |code, message: &str| Problem {
        code,
        severity: ProblemSeverity::Error,
        line_number: None,
        procedure_id: None,
        field: None,
        message: message.to_string(),
        suggested_codes: Vec::new(),
    };
    let mut problems = Vec::new();
    if billing_npi.is_none() {
        problems.push(claim_problem(
            ProblemCode::BillingNpiMissing,
            "The practice's billing NPI is missing.",
        ));
    }
    if tax_id.is_none() {
        problems.push(claim_problem(
            ProblemCode::TaxIdMissing,
            "The practice's tax id is missing.",
        ));
    }
    if member_id.is_none() {
        problems.push(claim_problem(
            ProblemCode::MemberIdMissing,
            "The subscriber's member id is missing.",
        ));
    }
    Ok(problems)
}

pub(super) fn filing_limit_overrun(
    db: &Db,
    claim: &ClaimProjection,
) -> Result<Option<FilingLimit>, ClaimError> {
    let lines = scrub_lines(db, &current_payload(db, &claim.id)?)?;
    let Some(oldest) = lines
        .iter()
        .min_by_key(|line| (line.service_date, line.line_number))
    else {
        return Ok(None);
    };
    let limit_days: Option<i64> = db.conn().query_row(
        "SELECT filing_limit_days FROM insurance_plan WHERE id = ?1",
        [&claim.insurance_plan_id],
        |row| row.get(0),
    )?;
    let Some(limit_days) = limit_days else {
        return Ok(None);
    };
    let today = local_time::local_today(db, &oldest.office_id).map_err(ReceiptError::Zone)?;
    let days_old = (today - oldest.service_date).num_days();
    Ok((days_old > limit_days).then_some(FilingLimit {
        days_old,
        limit_days,
    }))
}
