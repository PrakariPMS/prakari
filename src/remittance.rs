use std::fmt;

use chrono::NaiveDate;
use serde::Serialize;
use ts_rs::TS;

const ISA_LENGTH: usize = 106;
const ELEMENT_SEPARATOR_AT: usize = 3;
const COMPONENT_SEPARATOR_AT: usize = 104;
const TERMINATOR_AT: usize = 105;
const ISA_PARTS: usize = 17;
const ISA_VERSION: &str = "00501";
const ISA_TEST_INDICATOR: &str = "T";
const FUNCTIONAL_GROUP: &str = "HP";
const IMPLEMENTATION: &str = "005010X221";
const REMITTANCE_SET: &str = "835";
const CREDIT: &str = "C";
const NO_SERVICE_DATE: &str = "19000101";
const DATE_FORMAT: &str = "%Y%m%d";
const MAX_CENTS: i64 = 10_000_000_000_000;
const FIRST_CAS_REASON: usize = 2;
const LAST_CAS_REASON: usize = 17;
const CAS_TRIPLET: usize = 3;
const FIRST_PLB_PAIR: usize = 3;
const LAST_PLB_PAIR: usize = 13;
const PLB_PAIR: usize = 2;
const BPR_DATE: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemittanceError {
    NotX12,
    NotAnRemittance { kind: String },
    TestFile,
    WrongVersion,
    Damaged,
    DoesNotBalance { place: String },
}

impl fmt::Display for RemittanceError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotX12 => write!(out, "This is not an X12 file."),
            Self::NotAnRemittance { kind } => {
                write!(out, "This file is not an 835 remittance (it is a {kind}).")
            }
            Self::TestFile => write!(out, "This is a payer test file."),
            Self::WrongVersion => write!(out, "This remittance is not in the 005010X221 format."),
            Self::Damaged => write!(out, "The remittance file is cut short or damaged."),
            Self::DoesNotBalance { place } => write!(
                out,
                "The remittance does not balance ({place}). Post it by hand."
            ),
        }
    }
}

impl std::error::Error for RemittanceError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "RemittanceMethodPayload")]
pub enum PaymentMethod {
    Check,
    Eft,
    NoPayment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adjustment {
    pub group: String,
    pub reason: String,
    pub amount_cents: i64,
}

impl Adjustment {
    pub fn code(&self) -> String {
        format!("{}-{}", self.group, self.reason)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemittanceLine {
    pub code: String,
    pub submitted_code: String,
    pub charge_cents: i64,
    pub paid_cents: i64,
    pub paid_units: String,
    pub service_date: Option<NaiveDate>,
    pub allowed_cents: Option<i64>,
    pub control_number: String,
    pub remarks: Vec<String>,
    pub adjustments: Vec<Adjustment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemittanceClaim {
    pub control_number: String,
    pub status: String,
    pub charge_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: Option<i64>,
    pub payer_control_number: String,
    pub patient_last_name: String,
    pub patient_first_name: String,
    pub member_id: String,
    pub adjustments: Vec<Adjustment>,
    pub lines: Vec<RemittanceLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAdjustment {
    pub code: String,
    pub reference: Option<String>,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remittance {
    pub handling: String,
    pub total_cents: i64,
    pub method: PaymentMethod,
    pub paid_on: NaiveDate,
    pub trace: String,
    pub payer_id: String,
    pub payer_name: String,
    pub payer_code: String,
    pub payee_name: String,
    pub payee_id: String,
    pub claims: Vec<RemittanceClaim>,
    pub provider_adjustments: Vec<ProviderAdjustment>,
}

struct Delimiters {
    element: char,
    component: char,
    terminator: char,
}

struct Segment<'a> {
    parts: Vec<&'a str>,
}

impl<'a> Segment<'a> {
    fn id(&self) -> &'a str {
        self.parts.first().copied().unwrap_or("")
    }

    fn el(&self, number: usize) -> &'a str {
        self.parts.get(number).copied().unwrap_or("")
    }
}

pub fn parse(text: &str) -> Result<Vec<Remittance>, RemittanceError> {
    let text = text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    let delimiters = delimiters(text)?;
    let segments = segments(text, &delimiters);
    let sets = transaction_sets(&segments)?;
    let remittances = sets
        .iter()
        .map(|set| read_transaction(set, &delimiters))
        .collect::<Result<Vec<_>, _>>()?;
    for remittance in &remittances {
        check_balance(remittance)?;
    }
    Ok(remittances)
}

fn delimiters(text: &str) -> Result<Delimiters, RemittanceError> {
    let bytes = text.as_bytes();
    if bytes.len() < ISA_LENGTH || !text.starts_with("ISA") {
        return Err(RemittanceError::NotX12);
    }
    let found = [
        bytes[ELEMENT_SEPARATOR_AT],
        bytes[COMPONENT_SEPARATOR_AT],
        bytes[TERMINATOR_AT],
    ];
    let punctuation = found
        .iter()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_alphanumeric());
    let distinct = found[0] != found[1] && found[0] != found[2] && found[1] != found[2];
    if !punctuation || !distinct {
        return Err(RemittanceError::NotX12);
    }
    Ok(Delimiters {
        element: found[0] as char,
        component: found[1] as char,
        terminator: found[2] as char,
    })
}

fn segments<'a>(text: &'a str, delimiters: &Delimiters) -> Vec<Segment<'a>> {
    text.split(delimiters.terminator)
        .map(|segment| segment.trim_matches(['\r', '\n']))
        .filter(|segment| !segment.is_empty())
        .map(|segment| Segment {
            parts: segment.split(delimiters.element).collect(),
        })
        .collect()
}

fn transaction_sets<'s, 'a>(
    segments: &'s [Segment<'a>],
) -> Result<Vec<&'s [Segment<'a>]>, RemittanceError> {
    let isa = segments.first().ok_or(RemittanceError::NotX12)?;
    check_interchange_header(isa)?;
    let rest = &segments[1..];
    if rest.iter().any(|segment| segment.id() == "ISA") {
        return Err(RemittanceError::Damaged);
    }
    refuse_other_transactions(rest)?;
    let mut sets = Vec::new();
    let mut groups = 0;
    let mut at = 0;
    while rest.get(at).is_some_and(|segment| segment.id() == "GS") {
        at = read_group(rest, at, &mut sets)?;
        groups += 1;
    }
    let trailer = rest
        .get(at)
        .filter(|segment| segment.id() == "IEA")
        .ok_or(RemittanceError::Damaged)?;
    let closed =
        at + 1 == rest.len() && trailer.el(1) == groups.to_string() && trailer.el(2) == isa.el(13);
    if !closed || sets.is_empty() {
        return Err(RemittanceError::Damaged);
    }
    Ok(sets)
}

fn check_interchange_header(isa: &Segment) -> Result<(), RemittanceError> {
    if isa.parts.len() != ISA_PARTS {
        return Err(RemittanceError::NotX12);
    }
    if isa.el(12) != ISA_VERSION {
        return Err(RemittanceError::WrongVersion);
    }
    if isa.el(15) == ISA_TEST_INDICATOR {
        return Err(RemittanceError::TestFile);
    }
    Ok(())
}

fn refuse_other_transactions(segments: &[Segment]) -> Result<(), RemittanceError> {
    match segments
        .iter()
        .find(|segment| segment.id() == "ST" && segment.el(1) != REMITTANCE_SET)
    {
        Some(set) => Err(RemittanceError::NotAnRemittance {
            kind: set.el(1).to_string(),
        }),
        None => Ok(()),
    }
}

fn read_group<'s, 'a>(
    rest: &'s [Segment<'a>],
    start: usize,
    sets: &mut Vec<&'s [Segment<'a>]>,
) -> Result<usize, RemittanceError> {
    let header = &rest[start];
    if header.el(1) != FUNCTIONAL_GROUP || !header.el(8).starts_with(IMPLEMENTATION) {
        return Err(RemittanceError::WrongVersion);
    }
    let mut at = start + 1;
    let mut count = 0;
    while rest.get(at).is_some_and(|segment| segment.id() == "ST") {
        let end = at
            + rest[at..]
                .iter()
                .position(|segment| segment.id() == "SE")
                .ok_or(RemittanceError::Damaged)?;
        let set = &rest[at..=end];
        check_set_counts(set)?;
        sets.push(set);
        count += 1;
        at = end + 1;
    }
    let trailer = rest
        .get(at)
        .filter(|segment| segment.id() == "GE")
        .ok_or(RemittanceError::Damaged)?;
    if trailer.el(1) != count.to_string() || trailer.el(2) != header.el(6) {
        return Err(RemittanceError::Damaged);
    }
    Ok(at + 1)
}

fn check_set_counts(set: &[Segment]) -> Result<(), RemittanceError> {
    let (Some(header), Some(trailer)) = (set.first(), set.last()) else {
        return Err(RemittanceError::Damaged);
    };
    let nested = set[1..].iter().any(|segment| segment.id() == "ST");
    if nested || trailer.el(1) != set.len().to_string() || trailer.el(2) != header.el(2) {
        return Err(RemittanceError::Damaged);
    }
    Ok(())
}

fn parse_cents(text: &str) -> Option<i64> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let fraction_valid = fraction.is_none_or(|part| (1..=2).contains(&part.len()) && digits(part));
    if !digits(whole) || !fraction_valid || (whole.is_empty() && fraction.is_none()) {
        return None;
    }
    let whole_cents = match whole {
        "" => 0,
        digits => digits.parse::<i64>().ok()?.checked_mul(100)?,
    };
    let fraction_cents = match fraction {
        None => 0,
        Some(part) if part.len() == 1 => part.parse::<i64>().ok()? * 10,
        Some(part) => part.parse::<i64>().ok()?,
    };
    let cents = whole_cents.checked_add(fraction_cents)?;
    if cents > MAX_CENTS {
        return None;
    }
    Some(if negative { -cents } else { cents })
}

fn cents(text: &str) -> Result<i64, RemittanceError> {
    parse_cents(text).ok_or(RemittanceError::Damaged)
}

fn parse_date(text: &str) -> Option<NaiveDate> {
    if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    NaiveDate::parse_from_str(text, DATE_FORMAT).ok()
}

fn single<'s, 'a>(set: &'s [Segment<'a>], id: &str) -> Result<&'s Segment<'a>, RemittanceError> {
    let mut found = set.iter().filter(|segment| segment.id() == id);
    match (found.next(), found.next()) {
        (Some(segment), None) => Ok(segment),
        _ => Err(RemittanceError::Damaged),
    }
}

fn read_transaction(
    set: &[Segment],
    delimiters: &Delimiters,
) -> Result<Remittance, RemittanceError> {
    let payment = single(set, "BPR")?;
    let trace = single(set, "TRN")?;
    let mut remittance = Remittance {
        handling: payment.el(1).to_string(),
        total_cents: payment_total(payment)?,
        method: payment_method(payment.el(4))?,
        paid_on: parse_date(payment.el(BPR_DATE)).ok_or(RemittanceError::Damaged)?,
        trace: trace.el(2).to_string(),
        payer_id: trace.el(3).to_string(),
        payer_name: String::new(),
        payer_code: String::new(),
        payee_name: String::new(),
        payee_id: String::new(),
        claims: Vec::new(),
        provider_adjustments: Vec::new(),
    };
    if remittance.trace.is_empty() {
        return Err(RemittanceError::Damaged);
    }
    for segment in set {
        read_segment(&mut remittance, segment, delimiters)?;
    }
    Ok(remittance)
}

fn payment_total(payment: &Segment) -> Result<i64, RemittanceError> {
    let total = cents(payment.el(2))?;
    if total < 0 || payment.el(3) != CREDIT {
        return Err(RemittanceError::Damaged);
    }
    Ok(total)
}

fn payment_method(code: &str) -> Result<PaymentMethod, RemittanceError> {
    match code {
        "CHK" => Ok(PaymentMethod::Check),
        "ACH" => Ok(PaymentMethod::Eft),
        "NON" => Ok(PaymentMethod::NoPayment),
        _ => Err(RemittanceError::Damaged),
    }
}

fn read_segment(
    remittance: &mut Remittance,
    segment: &Segment,
    delimiters: &Delimiters,
) -> Result<(), RemittanceError> {
    match segment.id() {
        "N1" if remittance.claims.is_empty() => read_party(remittance, segment),
        "CLP" => remittance.claims.push(read_claim(segment)?),
        "PLB" => remittance
            .provider_adjustments
            .extend(read_provider_adjustments(segment, delimiters)?),
        id => match remittance.claims.last_mut() {
            Some(claim) => read_claim_segment(claim, segment, delimiters)?,
            None if id == "SVC" || id == "CAS" => return Err(RemittanceError::Damaged),
            None => {}
        },
    }
    Ok(())
}

fn read_party(remittance: &mut Remittance, segment: &Segment) {
    let name = segment.el(2).to_string();
    match segment.el(1) {
        "PR" => {
            remittance.payer_name = name;
            remittance.payer_code = segment.el(4).to_string();
        }
        "PE" => {
            remittance.payee_name = name;
            remittance.payee_id = segment.el(4).to_string();
        }
        _ => {}
    }
}

fn read_claim(segment: &Segment) -> Result<RemittanceClaim, RemittanceError> {
    if segment.el(1).is_empty() {
        return Err(RemittanceError::Damaged);
    }
    let patient_cents = match segment.el(5) {
        "" => None,
        text => Some(cents(text)?),
    };
    Ok(RemittanceClaim {
        control_number: segment.el(1).to_string(),
        status: segment.el(2).to_string(),
        charge_cents: cents(segment.el(3))?,
        paid_cents: cents(segment.el(4))?,
        patient_cents,
        payer_control_number: segment.el(7).to_string(),
        patient_last_name: String::new(),
        patient_first_name: String::new(),
        member_id: String::new(),
        adjustments: Vec::new(),
        lines: Vec::new(),
    })
}

fn read_claim_segment(
    claim: &mut RemittanceClaim,
    segment: &Segment,
    delimiters: &Delimiters,
) -> Result<(), RemittanceError> {
    match segment.id() {
        "NM1" if segment.el(1) == "QC" => {
            claim.patient_last_name = segment.el(3).to_string();
            claim.patient_first_name = segment.el(4).to_string();
            claim.member_id = segment.el(9).to_string();
        }
        "SVC" => claim.lines.push(read_line(segment, delimiters)?),
        "CAS" => {
            let adjustments = read_adjustments(segment)?;
            match claim.lines.last_mut() {
                Some(line) => line.adjustments.extend(adjustments),
                None => claim.adjustments.extend(adjustments),
            }
        }
        _ => {
            if let Some(line) = claim.lines.last_mut() {
                read_line_segment(line, segment)?;
            }
        }
    }
    Ok(())
}

fn read_line(
    segment: &Segment,
    delimiters: &Delimiters,
) -> Result<RemittanceLine, RemittanceError> {
    let code = service_code(segment.el(1), delimiters)?;
    let submitted_code = match segment.el(6) {
        "" => code.clone(),
        composite => service_code(composite, delimiters)?,
    };
    Ok(RemittanceLine {
        code,
        submitted_code,
        charge_cents: cents(segment.el(2))?,
        paid_cents: cents(segment.el(3))?,
        paid_units: segment.el(5).to_string(),
        service_date: None,
        allowed_cents: None,
        control_number: String::new(),
        remarks: Vec::new(),
        adjustments: Vec::new(),
    })
}

fn service_code(composite: &str, delimiters: &Delimiters) -> Result<String, RemittanceError> {
    composite
        .split(delimiters.component)
        .nth(1)
        .filter(|code| !code.is_empty())
        .map(str::to_string)
        .ok_or(RemittanceError::Damaged)
}

fn read_line_segment(line: &mut RemittanceLine, segment: &Segment) -> Result<(), RemittanceError> {
    match (segment.id(), segment.el(1)) {
        ("DTM", "472") => {
            line.service_date = Some(segment.el(2))
                .filter(|text| *text != NO_SERVICE_DATE)
                .and_then(parse_date);
        }
        ("AMT", "B6") => line.allowed_cents = Some(cents(segment.el(2))?),
        ("REF", "6R") => line.control_number = segment.el(2).to_string(),
        ("LQ", "HE") => line.remarks.push(segment.el(2).to_string()),
        _ => {}
    }
    Ok(())
}

fn read_adjustments(segment: &Segment) -> Result<Vec<Adjustment>, RemittanceError> {
    let group = segment.el(1);
    if group.is_empty() {
        return Err(RemittanceError::Damaged);
    }
    let mut adjustments = Vec::new();
    for reason_at in (FIRST_CAS_REASON..=LAST_CAS_REASON).step_by(CAS_TRIPLET) {
        let reason = segment.el(reason_at);
        if reason.is_empty() {
            break;
        }
        adjustments.push(Adjustment {
            group: group.to_string(),
            reason: reason.to_string(),
            amount_cents: cents(segment.el(reason_at + 1))?,
        });
    }
    Ok(adjustments)
}

fn read_provider_adjustments(
    segment: &Segment,
    delimiters: &Delimiters,
) -> Result<Vec<ProviderAdjustment>, RemittanceError> {
    let mut adjustments = Vec::new();
    for code_at in (FIRST_PLB_PAIR..=LAST_PLB_PAIR).step_by(PLB_PAIR) {
        let mut composite = segment.el(code_at).split(delimiters.component);
        let code = composite.next().unwrap_or("");
        if code.is_empty() {
            break;
        }
        adjustments.push(ProviderAdjustment {
            code: code.to_string(),
            reference: composite
                .next()
                .filter(|reference| !reference.is_empty())
                .map(str::to_string),
            amount_cents: cents(segment.el(code_at + 1))?,
        });
    }
    Ok(adjustments)
}

fn adjusted_cents(adjustments: &[Adjustment]) -> i64 {
    adjustments
        .iter()
        .map(|adjustment| adjustment.amount_cents)
        .sum()
}

fn check_balance(remittance: &Remittance) -> Result<(), RemittanceError> {
    for claim in &remittance.claims {
        for line in &claim.lines {
            if line.charge_cents - line.paid_cents != adjusted_cents(&line.adjustments) {
                return Err(unbalanced(format!(
                    "claim {}, line {}",
                    claim.control_number, line.submitted_code
                )));
            }
        }
        let adjusted = adjusted_cents(&claim.adjustments)
            + claim
                .lines
                .iter()
                .map(|line| adjusted_cents(&line.adjustments))
                .sum::<i64>();
        if claim.charge_cents - claim.paid_cents != adjusted {
            return Err(unbalanced(format!("claim {}", claim.control_number)));
        }
    }
    let paid: i64 = remittance.claims.iter().map(|claim| claim.paid_cents).sum();
    let withheld: i64 = remittance
        .provider_adjustments
        .iter()
        .map(|adjustment| adjustment.amount_cents)
        .sum();
    if paid - withheld != remittance.total_cents {
        return Err(unbalanced(format!("payment {}", remittance.trace)));
    }
    Ok(())
}

fn unbalanced(place: String) -> RemittanceError {
    RemittanceError::DoesNotBalance { place }
}
