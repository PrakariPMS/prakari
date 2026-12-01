use chrono::{Months, NaiveDate};
pub use prakari_rules::coverage_order::Reason as CoverageOrderReason;
use prakari_rules::coverage_order::{self, Candidate, Primary};
use prakari_rules::patient_record_lifecycle::{
    ACTIVE_RECORD_STATE, MERGED_RECORD_STATE, PatientRecordAction, PatientRecordState,
};
use rusqlite::{OptionalExtension, params};

use crate::commands::{
    self, Command, CommandError, CommandRequest, ReadOutcome, ReadTarget, Reader, authorize_read,
};
use crate::communication::{self, CommunicationPreference, MarketingConsent};
use crate::dates::{SqlDate, instant_text};
use crate::db::Db;
use crate::documents::{self, DocumentError, DocumentFile, DocumentKind, NewDocument};
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::outreach::{self, OutreachStop};
use crate::patients::{
    self, NewPatient, NewPerson, PatientMergeRedirect, PatientRecallPlan, ProviderOfRecord,
    display_name, first_chart_number,
};
use crate::permissions::{self, Access, Permission};
use crate::referral_sources::{self, PatientReferral};
use crate::referrals::{self, IncomingReferralView, ReferralError};
use crate::verifications::{self, VerificationView};

const REGISTER_PATIENT: &str = "register_patient";
const OVERRIDE_DUPLICATE_PATIENT: &str = "override_duplicate_patient";
const ADD_COVERAGE: &str = "add_coverage";
pub const SCAN_INSURANCE_CARD: &str = "scan_insurance_card";
const UNFILED_CARD_FILES: &str = "unfiled_card_files";
const COVERAGE_CARD_FILE: &str = "coverage_card_file";
const SUGGEST_COVERAGE_ORDER: &str = "suggest_coverage_order";
const INSURANCE_PLANS: &str = "insurance_plans";
const REGISTRATION_VIEW: &str = "registration_view";
const PATIENT_TABLE: &str = "patient";
const COVERAGE_TABLE: &str = "coverage";
const COVERAGE_DOCUMENT_TABLE: &str = "coverage_document";
const ALLOWED_CARD_MEDIA_TYPES: [&str; 4] =
    ["image/png", "image/jpeg", "application/pdf", "image/webp"];
const ADULT_AGE_MONTHS: u32 = 18 * 12;
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registrant<'a> {
    New(NewPerson<'a>),
    Existing(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRegistration<'a> {
    pub registrant: Registrant<'a>,
    pub home_office_id: &'a str,
    pub responsible_person_id: Option<&'a str>,
    pub duplicate_override: Option<&'a str>,
    pub referral_source_id: Option<&'a str>,
    pub referral_note: Option<&'a str>,
    pub referring_provider_id: Option<&'a str>,
    pub incoming_referral_reason: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateCandidate {
    pub person_id: String,
    pub patient_id: Option<String>,
    pub display_name: String,
    pub birth_date: Option<NaiveDate>,
    pub mobile_phone: Option<String>,
    pub chart_number: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriberRelationship {
    SelfSubscriber,
    Spouse,
    Child,
    Other,
}

impl SubscriberRelationship {
    pub fn as_str(self) -> &'static str {
        match self {
            SubscriberRelationship::SelfSubscriber => "self",
            SubscriberRelationship::Spouse => "spouse",
            SubscriberRelationship::Child => "child",
            SubscriberRelationship::Other => "other",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            SubscriberRelationship::SelfSubscriber,
            SubscriberRelationship::Spouse,
            SubscriberRelationship::Child,
            SubscriberRelationship::Other,
        ]
        .into_iter()
        .find(|relationship| relationship.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageOrdinal {
    Primary,
    Secondary,
}

impl CoverageOrdinal {
    pub fn as_str(self) -> &'static str {
        match self {
            CoverageOrdinal::Primary => "primary",
            CoverageOrdinal::Secondary => "secondary",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        [CoverageOrdinal::Primary, CoverageOrdinal::Secondary]
            .into_iter()
            .find(|ordinal| ordinal.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewCoverage<'a> {
    pub patient_id: &'a str,
    pub insurance_plan_id: &'a str,
    pub subscriber_person_id: &'a str,
    pub subscriber_relationship: SubscriberRelationship,
    pub member_id: Option<&'a str>,
    pub group_number: Option<&'a str>,
    pub ordinal: CoverageOrdinal,
    pub effective_from: NaiveDate,
    pub demote_existing_primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageOrderQuery<'a> {
    pub patient_id: &'a str,
    pub insurance_plan_id: &'a str,
    pub subscriber_person_id: &'a str,
    pub subscriber_relationship: SubscriberRelationship,
    pub effective_from: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageOrderSuggestion {
    pub suggested_ordinal: Option<CoverageOrdinal>,
    pub reason: Option<CoverageOrderReason>,
    pub swap_existing_primary_plan_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlanKind {
    #[default]
    Ppo,
    Dhmo,
}

impl PlanKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PlanKind::Ppo => "ppo",
            PlanKind::Dhmo => "dhmo",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "ppo" => Some(PlanKind::Ppo),
            "dhmo" => Some(PlanKind::Dhmo),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanListing {
    pub insurance_plan_id: String,
    pub name: String,
    pub carrier_id: String,
    pub carrier_name: String,
    pub is_medicaid: bool,
    pub plan_kind: PlanKind,
    pub monthly_capitation_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponsibleView {
    pub person_id: String,
    pub display_name: String,
    pub mobile_phone: Option<String>,
    pub is_self: bool,
    pub is_guardian: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageCardSide {
    Front,
    Back,
    Both,
}

impl CoverageCardSide {
    pub const ALL: [CoverageCardSide; 3] = [Self::Front, Self::Back, Self::Both];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Back => "back",
            Self::Both => "both",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewCoverageCard<'a> {
    pub coverage: NewCoverage<'a>,
    pub relative_path: &'a str,
    pub side: CoverageCardSide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedCoverageCard {
    pub coverage_id: String,
    pub coverage_document_id: String,
    pub document_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageDocumentView {
    pub coverage_document_id: String,
    pub document_id: String,
    pub side: CoverageCardSide,
    pub file_name: String,
    pub media_type: String,
    pub scanned_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageView {
    pub coverage_id: String,
    pub insurance_plan_id: String,
    pub plan_name: String,
    pub carrier_name: String,
    pub plan_kind: PlanKind,
    pub monthly_capitation_cents: Option<i64>,
    pub subscriber_person_id: String,
    pub subscriber_name: String,
    pub subscriber_relationship: SubscriberRelationship,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub ordinal: CoverageOrdinal,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub verifications: Vec<VerificationView>,
    pub card_documents: Vec<CoverageDocumentView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationView {
    pub patient_id: String,
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<NaiveDate>,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub preferred_name: Option<String>,
    pub sex: Option<String>,
    pub language: Option<String>,
    pub interpreter_needed: bool,
    pub provider_of_record: Option<ProviderOfRecord>,
    pub responsible_party: Option<ResponsibleView>,
    pub coverage: Vec<CoverageView>,
    pub recall_plan: PatientRecallPlan,
    pub referral: Option<PatientReferral>,
    pub incoming_referrals: Vec<IncomingReferralView>,
    pub outreach_stop: Option<OutreachStop>,
    pub communication_preference: Option<CommunicationPreference>,
    pub marketing_consent: Option<MarketingConsent>,
    pub allowed_actions: Vec<PatientRecordAction>,
    pub merged_into: Option<PatientMergeRedirect>,
}

#[derive(Debug)]
pub enum RegistrationError {
    DuplicateCandidates(Vec<DuplicateCandidate>),
    OverrideReasonRequired,
    GuardianRequired,
    AlreadyAPatient,
    BirthDateRequired,
    UnknownPerson,
    UnknownPatient,
    UnknownPlan,
    SelfSubscriberMustBeThePatient,
    CoverageOverlaps,
    CannotDemotePrimary,
    NoPrimaryToDemote,
    ReferralSourceNameRequired,
    ReferralSourceNameTaken,
    ReferralSourceUnknown,
    ReferralSourceRetired,
    ReferralNoteNeedsSource,
    UnsupportedCardMediaType,
    UnknownCoverageCard,
    Document(DocumentError),
    ReferringProviderUnknown,
    ReferringProviderRetired,
    ReferringProviderWrongDirection,
    ReferringProviderSourceMismatch,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for RegistrationError {
    fn from(failure: rusqlite::Error) -> Self {
        RegistrationError::Database(failure)
    }
}

impl From<DocumentError> for RegistrationError {
    fn from(failure: DocumentError) -> Self {
        match failure {
            DocumentError::Database(failure) => RegistrationError::Database(failure),
            other => RegistrationError::Document(other),
        }
    }
}

impl From<ZoneError> for RegistrationError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(failure) => RegistrationError::Database(failure),
            other => RegistrationError::Zone(other),
        }
    }
}

impl From<RegistrationError> for CommandError {
    fn from(failure: RegistrationError) -> Self {
        match failure {
            RegistrationError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Registration(other),
        }
    }
}

struct Registrar<'a> {
    registration: &'a NewRegistration<'a>,
    practice_id: String,
    today: NaiveDate,
}

pub fn register_patient(
    db: &Db,
    request: &CommandRequest,
    registration: &NewRegistration,
) -> Result<Registered, CommandError> {
    let patient_id = commands::run_refusable(
        db,
        REGISTER_PATIENT,
        request,
        EDIT,
        None,
        |db, command_id| register(db, request, registration, command_id),
    )?;
    Ok(read_registered(db, &patient_id)?)
}

fn register(
    db: &Db,
    request: &CommandRequest,
    registration: &NewRegistration,
    command_id: &str,
) -> Result<String, RegistrationError> {
    let registered = register_core(db, request, registration, command_id, true)?;
    Ok(registered.patient_id)
}

pub(crate) fn register_in_command(
    db: &Db,
    request: &CommandRequest,
    registration: &NewRegistration,
    command_id: &str,
) -> Result<Registered, RegistrationError> {
    register_core(db, request, registration, command_id, false)
}

fn register_core(
    db: &Db,
    request: &CommandRequest,
    registration: &NewRegistration,
    command_id: &str,
    audit_register: bool,
) -> Result<Registered, RegistrationError> {
    let registrar = Registrar {
        registration,
        practice_id: practice_of_office(db, registration.home_office_id)?,
        today: local_time::local_today(db, registration.home_office_id)?,
    };
    let incoming_provider = match registration.referring_provider_id {
        Some(provider_id) => {
            let resolved =
                referrals::resolve_incoming_provider(db, &registrar.practice_id, provider_id)
                    .map_err(|failure| match failure {
                        ReferralError::ProviderRetired => {
                            RegistrationError::ReferringProviderRetired
                        }
                        ReferralError::ProviderWrongDirection => {
                            RegistrationError::ReferringProviderWrongDirection
                        }
                        ReferralError::Database(database) => RegistrationError::Database(database),
                        _ => RegistrationError::ReferringProviderUnknown,
                    })?;
            if let Some(given_source_id) = registration.referral_source_id
                && given_source_id != resolved.referral_source_id
            {
                return Err(RegistrationError::ReferringProviderSourceMismatch);
            }
            Some(resolved)
        }
        None => match registration.referral_source_id {
            Some(source_id) => {
                referrals::incoming_provider_for_source(db, &registrar.practice_id, source_id)?
            }
            None => None,
        },
    };
    let effective_source_id = incoming_provider
        .as_ref()
        .map(|resolved| resolved.referral_source_id.as_str())
        .or(registration.referral_source_id);
    let effective_note = registration
        .incoming_referral_reason
        .or(registration.referral_note);
    let referral = referral_sources::chosen_referral(
        db,
        &registrar.practice_id,
        effective_source_id,
        effective_note,
    )?;
    let (birth_date, own_person_id) = registrar.registrant_facts(db)?;
    let overridden = registrar.check_duplicates(db)?;
    let responsible_person_id = registrar.responsible_person(db, birth_date, own_person_id)?;
    let person_id = match registration.registrant {
        Registrant::New(person) => patients::insert_person(db, &person)?,
        Registrant::Existing(person_id) => person_id.to_string(),
    };
    let patient_id = new_ulid(db)?;
    patients::insert_patient(
        db,
        &patient_id,
        &NewPatient {
            person_id: &person_id,
            practice_id: &registrar.practice_id,
            home_office_id: registration.home_office_id,
        },
    )?;
    patients::insert_office_chart(db, &patient_id)?;
    referral_sources::store_referral(db, &patient_id, referral.as_ref())?;
    if let Some(resolved) = &incoming_provider {
        referrals::insert_incoming_referral_row(
            db,
            &patient_id,
            registration.home_office_id,
            resolved,
            effective_note,
            registrar.today,
            command_id,
        )?;
    }
    insert_opening_responsible_party(
        db,
        &patient_id,
        responsible_person_id.as_deref().unwrap_or(&person_id),
        registrar.today,
    )?;
    if audit_register {
        commands::audit_success(
            db,
            request,
            REGISTER_PATIENT,
            PATIENT_TABLE,
            &patient_id,
            Some(&patient_id),
            command_id,
        )?;
    }
    if let Some(reason) = overridden {
        store_override(db, &patient_id, reason)?;
        commands::audit_success(
            db,
            request,
            OVERRIDE_DUPLICATE_PATIENT,
            PATIENT_TABLE,
            &patient_id,
            Some(&patient_id),
            command_id,
        )?;
    }
    Ok(read_registered(db, &patient_id)?)
}

impl Registrar<'_> {
    fn registrant_facts(&self, db: &Db) -> Result<(NaiveDate, Option<String>), RegistrationError> {
        match self.registration.registrant {
            Registrant::New(person) => Ok((
                person
                    .birth_date
                    .ok_or(RegistrationError::BirthDateRequired)?,
                None,
            )),
            Registrant::Existing(person_id) => {
                let stored: Option<Option<SqlDate>> = db
                    .conn()
                    .query_row(
                        "SELECT birth_date FROM person WHERE id = ?1 AND record_state = ?2",
                        params![person_id, ACTIVE_RECORD_STATE],
                        |row| row.get(0),
                    )
                    .optional()?;
                let birth_date = stored.ok_or(RegistrationError::UnknownPerson)?;
                let already_a_patient: bool = db.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM patient WHERE person_id = ?1)",
                    [person_id],
                    |row| row.get(0),
                )?;
                if already_a_patient {
                    return Err(RegistrationError::AlreadyAPatient);
                }
                Ok((
                    birth_date.ok_or(RegistrationError::BirthDateRequired)?.0,
                    Some(person_id.to_string()),
                ))
            }
        }
    }

    fn check_duplicates<'r>(&'r self, db: &Db) -> Result<Option<&'r str>, RegistrationError> {
        let Registrant::New(person) = self.registration.registrant else {
            return Ok(None);
        };
        let candidates = duplicate_candidates(db, &person)?;
        if candidates.is_empty() {
            return Ok(None);
        }
        match self.registration.duplicate_override {
            None => Err(RegistrationError::DuplicateCandidates(candidates)),
            Some(reason) if reason.trim().is_empty() => {
                Err(RegistrationError::OverrideReasonRequired)
            }
            Some(reason) => Ok(Some(reason)),
        }
    }

    fn responsible_person(
        &self,
        db: &Db,
        birth_date: NaiveDate,
        own_person_id: Option<String>,
    ) -> Result<Option<String>, RegistrationError> {
        let other = self
            .registration
            .responsible_person_id
            .filter(|responsible| Some(*responsible) != own_person_id.as_deref());
        match other {
            Some(person_id) => {
                require_active_person(db, person_id)?;
                Ok(Some(person_id.to_string()))
            }
            None if is_minor(birth_date, self.today) => Err(RegistrationError::GuardianRequired),
            None => Ok(None),
        }
    }
}

fn practice_of_office(db: &Db, office_id: &str) -> Result<String, RegistrationError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(RegistrationError::Zone(ZoneError::UnknownOffice))
}

fn require_active_person(db: &Db, person_id: &str) -> Result<(), RegistrationError> {
    let found: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
        params![person_id, ACTIVE_RECORD_STATE],
        |row| row.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(RegistrationError::UnknownPerson)
    }
}

pub(crate) fn is_minor(birth_date: NaiveDate, today: NaiveDate) -> bool {
    birth_date
        .checked_add_months(Months::new(ADULT_AGE_MONTHS))
        .is_some_and(|adult_on| adult_on > today)
}

fn duplicate_candidates(db: &Db, person: &NewPerson) -> rusqlite::Result<Vec<DuplicateCandidate>> {
    let phone = person.mobile_phone.and_then(patients::phone_digits);
    let mut statement = db.conn().prepare(
        "SELECT person.id, patient.id, person.first_name, person.last_name, \
                person.birth_date, person.mobile_phone \
         FROM person LEFT JOIN patient \
           ON patient.person_id = person.id AND patient.record_state = ?4 \
         WHERE person.record_state = ?4 \
           AND ((person.last_name = ?1 COLLATE NOCASE AND person.birth_date = ?2) \
                OR (?3 IS NOT NULL AND person.mobile_phone = ?3)) \
         ORDER BY person.id, patient.id",
    )?;
    let rows = statement.query_map(
        params![
            person.last_name,
            person.birth_date.map(SqlDate),
            phone,
            ACTIVE_RECORD_STATE,
        ],
        |row| {
            Ok(DuplicateCandidate {
                person_id: row.get(0)?,
                patient_id: row.get(1)?,
                display_name: display_name(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?),
                birth_date: row.get::<_, Option<SqlDate>>(4)?.map(|date| date.0),
                mobile_phone: row.get(5)?,
                chart_number: None,
            })
        },
    )?;
    let mut candidates = Vec::new();
    for row in rows {
        let mut candidate = row?;
        if let Some(patient_id) = &candidate.patient_id {
            candidate.chart_number = first_chart_number(db, patient_id)?;
        }
        candidates.push(candidate);
    }
    Ok(candidates)
}

pub(crate) fn insert_opening_responsible_party(
    db: &Db,
    patient_id: &str,
    person_id: &str,
    effective_from: NaiveDate,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            new_ulid(db)?,
            patient_id,
            person_id,
            SqlDate(effective_from)
        ],
    )?;
    Ok(())
}

fn store_override(db: &Db, patient_id: &str, reason: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE patient SET duplicate_override_reason = ?2 WHERE id = ?1",
        params![patient_id, reason],
    )?;
    Ok(())
}

fn read_registered(db: &Db, patient_id: &str) -> rusqlite::Result<Registered> {
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let chart_id =
        lists::office_chart_id(db, patient_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(Registered {
        patient_id: patient_id.to_string(),
        person_id,
        chart_id,
    })
}

pub fn add_coverage(
    db: &Db,
    request: &CommandRequest,
    coverage: &NewCoverage,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        ADD_COVERAGE,
        request,
        EDIT,
        Some(coverage.patient_id),
        |db, command_id| add(db, request, coverage, command_id),
    )
}

pub fn scan_insurance_card(
    db: &Db,
    request: &CommandRequest,
    card: &NewCoverageCard,
) -> Result<ScannedCoverageCard, CommandError> {
    let coverage_document_id = commands::run_refusable(
        db,
        SCAN_INSURANCE_CARD,
        request,
        EDIT,
        Some(card.coverage.patient_id),
        |db, command_id| write_scanned_card(db, request, card, command_id),
    )?;
    let (coverage_id, document_id): (String, String) = db.conn().query_row(
        "SELECT coverage_id, document_id FROM coverage_document WHERE id = ?1",
        [&coverage_document_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(ScannedCoverageCard {
        coverage_id,
        coverage_document_id,
        document_id,
    })
}

pub fn unfiled_card_files(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Vec<String>, CommandError> {
    unfiled_card_files_up_to(db, reader, patient_id, documents::LISTING_ENTRY_LIMIT)
}

pub fn unfiled_card_files_up_to(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    entry_limit: usize,
) -> Result<Vec<String>, CommandError> {
    commands::read(
        db,
        reader,
        UNFILED_CARD_FILES,
        EDIT,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| {
            let _ = active_patient(db, patient_id)?;
            let chart_id =
                lists::office_chart_id(db, patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
            documents::files_not_registered(db, &chart_id, entry_limit)
                .map_err(RegistrationError::from)
        },
    )
}

pub fn coverage_card_file(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    coverage_id: &str,
    document_id: &str,
) -> Result<DocumentFile, CommandError> {
    commands::read_or_audit_failure(
        db,
        reader,
        COVERAGE_CARD_FILE,
        VIEW,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| checked_card_file(db, patient_id, coverage_id, document_id),
        |failure| {
            matches!(
                failure,
                CommandError::Registration(RegistrationError::Document(inner))
                    if !matches!(inner, DocumentError::UnknownDocument)
            )
        },
    )
}

fn checked_card_file(
    db: &Db,
    patient_id: &str,
    coverage_id: &str,
    document_id: &str,
) -> Result<DocumentFile, RegistrationError> {
    let found: Option<String> = db
        .conn()
        .query_row(
            "SELECT coverage_document.document_id \
             FROM coverage_document \
             JOIN chart ON chart.id = coverage_document.chart_id \
             JOIN document ON document.id = coverage_document.document_id \
             WHERE chart.patient_id = ?1 \
               AND chart.role = 'office' \
               AND coverage_document.coverage_id = ?2 \
               AND coverage_document.document_id = ?3 \
               AND document.status = ?4",
            params![
                patient_id,
                coverage_id,
                document_id,
                documents::REGISTERED_STATUS,
            ],
            |row| row.get(0),
        )
        .optional()?;
    let stored_document_id = found.ok_or(RegistrationError::UnknownCoverageCard)?;
    documents::checked_file(db, &stored_document_id).map_err(RegistrationError::from)
}

pub(crate) fn insert_coverage_row(
    db: &Db,
    coverage: &NewCoverage,
) -> Result<(String, String), RegistrationError> {
    let (practice_id, patient_person_id) = active_patient(db, coverage.patient_id)?;
    let chart_id = lists::office_chart_id(db, coverage.patient_id)?
        .ok_or(RegistrationError::UnknownPatient)?;
    require_plan_of_practice(db, coverage.insurance_plan_id, &practice_id)?;
    require_active_person(db, coverage.subscriber_person_id)?;
    if coverage.subscriber_relationship == SubscriberRelationship::SelfSubscriber
        && coverage.subscriber_person_id != patient_person_id
    {
        return Err(RegistrationError::SelfSubscriberMustBeThePatient);
    }
    if coverage.demote_existing_primary {
        demote_active_primary(db, &chart_id, coverage)?;
    } else {
        if overlaps_after_ending_open_row(db, &chart_id, coverage)? {
            return Err(RegistrationError::CoverageOverlaps);
        }
        end_open_row_at_new_start(db, &chart_id, coverage)?;
    }
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, member_id, group_number, ordinal, \
                               effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            chart_id,
            coverage.insurance_plan_id,
            coverage.subscriber_person_id,
            coverage.subscriber_relationship.as_str(),
            coverage.member_id.filter(|member_id| !member_id.is_empty()),
            coverage
                .group_number
                .filter(|group_number| !group_number.is_empty()),
            coverage.ordinal.as_str(),
            SqlDate(coverage.effective_from),
        ],
    )?;
    Ok((id, chart_id))
}

fn add(
    db: &Db,
    request: &CommandRequest,
    coverage: &NewCoverage,
    command_id: &str,
) -> Result<String, RegistrationError> {
    let (id, _) = insert_coverage_row(db, coverage)?;
    commands::audit_success(
        db,
        request,
        ADD_COVERAGE,
        COVERAGE_TABLE,
        &id,
        Some(coverage.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn write_scanned_card(
    db: &Db,
    request: &CommandRequest,
    card: &NewCoverageCard,
    command_id: &Command,
) -> Result<String, RegistrationError> {
    let (coverage_id, chart_id) = insert_coverage_row(db, &card.coverage)?;
    let home_office_id: String = db.conn().query_row(
        "SELECT home_office_id FROM patient WHERE id = ?1",
        [card.coverage.patient_id],
        |row| row.get(0),
    )?;
    let today = local_time::local_today(db, &home_office_id)?;
    let registered = documents::append_registered_document(
        db,
        &NewDocument {
            chart_id: &chart_id,
            relative_path: card.relative_path,
            kind: DocumentKind::InsuranceCard,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: Some(today),
        },
        command_id,
    )?;
    if !ALLOWED_CARD_MEDIA_TYPES.contains(&registered.media_type) {
        return Err(RegistrationError::UnsupportedCardMediaType);
    }
    let coverage_document_id = new_ulid(db)?;
    let scanned_at = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO coverage_document \
         (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            coverage_document_id,
            coverage_id,
            chart_id,
            registered.document_id,
            card.side.as_str(),
            scanned_at,
            request.user_id,
            command_id.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        SCAN_INSURANCE_CARD,
        COVERAGE_DOCUMENT_TABLE,
        &coverage_document_id,
        Some(card.coverage.patient_id),
        command_id,
    )?;
    Ok(coverage_document_id)
}

pub(crate) fn active_patient(
    db: &Db,
    patient_id: &str,
) -> Result<(String, String), RegistrationError> {
    db.conn()
        .query_row(
            "SELECT patient.practice_id, patient.person_id FROM patient \
             WHERE patient.id = ?1 AND patient.record_state = ?2",
            params![patient_id, ACTIVE_RECORD_STATE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or(RegistrationError::UnknownPatient)
}

fn require_plan_of_practice(
    db: &Db,
    insurance_plan_id: &str,
    practice_id: &str,
) -> Result<(), RegistrationError> {
    let found: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM insurance_plan WHERE id = ?1 AND practice_id = ?2)",
        [insurance_plan_id, practice_id],
        |row| row.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(RegistrationError::UnknownPlan)
    }
}

fn overlaps_after_ending_open_row(
    db: &Db,
    chart_id: &str,
    coverage: &NewCoverage,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM coverage \
         WHERE chart_id = ?1 AND ordinal = ?2 \
           AND NOT (effective_to IS NULL AND effective_from < ?3) \
           AND COALESCE(effective_to, '9999-12-31') > ?3)",
        params![
            chart_id,
            coverage.ordinal.as_str(),
            SqlDate(coverage.effective_from)
        ],
        |row| row.get(0),
    )
}

fn end_open_row_at_new_start(
    db: &Db,
    chart_id: &str,
    coverage: &NewCoverage,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE coverage SET effective_to = ?3 \
         WHERE chart_id = ?1 AND ordinal = ?2 AND effective_to IS NULL AND effective_from < ?3",
        params![
            chart_id,
            coverage.ordinal.as_str(),
            SqlDate(coverage.effective_from)
        ],
    )?;
    Ok(())
}

fn demote_active_primary(
    db: &Db,
    chart_id: &str,
    coverage: &NewCoverage,
) -> Result<(), RegistrationError> {
    if coverage.ordinal != CoverageOrdinal::Primary {
        return Err(RegistrationError::CannotDemotePrimary);
    }
    let existing: Option<(String, NaiveDate, Option<NaiveDate>)> = db
        .conn()
        .query_row(
            "SELECT id, effective_from, effective_to FROM coverage \
             WHERE chart_id = ?1 AND ordinal = ?2 \
               AND effective_from <= ?3 \
               AND (effective_to IS NULL OR ?3 < effective_to)",
            params![
                chart_id,
                CoverageOrdinal::Primary.as_str(),
                SqlDate(coverage.effective_from)
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, SqlDate>(1)?.0,
                    row.get::<_, Option<SqlDate>>(2)?.map(|date| date.0),
                ))
            },
        )
        .optional()?;
    let Some((existing_id, existing_from, existing_to)) = existing else {
        return Err(RegistrationError::NoPrimaryToDemote);
    };
    if secondary_overlaps_interval(db, chart_id, existing_from, existing_to)?
        || other_primary_overlaps_from(db, chart_id, &existing_id, coverage.effective_from)?
    {
        return Err(RegistrationError::CoverageOverlaps);
    }
    db.conn().execute(
        "UPDATE coverage SET ordinal = ?2 WHERE id = ?1",
        params![existing_id, CoverageOrdinal::Secondary.as_str()],
    )?;
    Ok(())
}

fn secondary_overlaps_interval(
    db: &Db,
    chart_id: &str,
    from: NaiveDate,
    to: Option<NaiveDate>,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM coverage \
         WHERE chart_id = ?1 AND ordinal = ?2 \
           AND effective_from < COALESCE(?4, '9999-12-31') \
           AND ?3 < COALESCE(effective_to, '9999-12-31'))",
        params![
            chart_id,
            CoverageOrdinal::Secondary.as_str(),
            SqlDate(from),
            to.map(SqlDate)
        ],
        |row| row.get(0),
    )
}

fn other_primary_overlaps_from(
    db: &Db,
    chart_id: &str,
    excluding_id: &str,
    from: NaiveDate,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM coverage \
         WHERE chart_id = ?1 AND ordinal = ?2 AND id <> ?3 \
           AND COALESCE(effective_to, '9999-12-31') > ?4)",
        params![
            chart_id,
            CoverageOrdinal::Primary.as_str(),
            excluding_id,
            SqlDate(from)
        ],
        |row| row.get(0),
    )
}

struct ActiveOrderRow {
    ordinal: CoverageOrdinal,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
    plan_label: String,
    candidate: Candidate,
}

fn rule_relationship(relationship: SubscriberRelationship) -> coverage_order::Relationship {
    match relationship {
        SubscriberRelationship::SelfSubscriber => coverage_order::Relationship::SelfSubscriber,
        SubscriberRelationship::Spouse => coverage_order::Relationship::Spouse,
        SubscriberRelationship::Child => coverage_order::Relationship::Child,
        SubscriberRelationship::Other => coverage_order::Relationship::Other,
    }
}

fn plan_is_medicaid(
    db: &Db,
    insurance_plan_id: &str,
    practice_id: &str,
) -> Result<bool, RegistrationError> {
    let flag: Option<i64> = db
        .conn()
        .query_row(
            "SELECT is_medicaid FROM insurance_plan WHERE id = ?1 AND practice_id = ?2",
            [insurance_plan_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    flag.map(|value| value == 1)
        .ok_or(RegistrationError::UnknownPlan)
}

fn active_person_birth_date(
    db: &Db,
    person_id: &str,
) -> Result<Option<NaiveDate>, RegistrationError> {
    let stored: Option<Option<SqlDate>> = db
        .conn()
        .query_row(
            "SELECT birth_date FROM person WHERE id = ?1 AND record_state = ?2",
            params![person_id, ACTIVE_RECORD_STATE],
            |row| row.get(0),
        )
        .optional()?;
    stored
        .map(|date| date.map(|value| value.0))
        .ok_or(RegistrationError::UnknownPerson)
}

fn active_coverages_on(
    db: &Db,
    chart_id: &str,
    effective_from: NaiveDate,
) -> rusqlite::Result<Vec<ActiveOrderRow>> {
    let mut statement = db.conn().prepare(
        "SELECT coverage.ordinal, coverage.subscriber_relationship, subscriber.birth_date, \
                plan.is_medicaid, coverage.effective_from, coverage.effective_to, \
                carrier.name, plan.name \
         FROM coverage \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         JOIN person subscriber ON subscriber.id = coverage.subscriber_person_id \
         WHERE coverage.chart_id = ?1 \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to)",
    )?;
    statement
        .query_map(params![chart_id, SqlDate(effective_from)], |row| {
            let ordinal_text: String = row.get(0)?;
            let relationship_text: String = row.get(1)?;
            let birth_date: Option<SqlDate> = row.get(2)?;
            let is_medicaid: i64 = row.get(3)?;
            let row_from: SqlDate = row.get(4)?;
            let row_to: Option<SqlDate> = row.get(5)?;
            let carrier_name: String = row.get(6)?;
            let plan_name: String = row.get(7)?;
            let ordinal =
                CoverageOrdinal::parse(&ordinal_text).ok_or(rusqlite::Error::InvalidQuery)?;
            let relationship = SubscriberRelationship::parse(&relationship_text)
                .ok_or(rusqlite::Error::InvalidQuery)?;
            Ok(ActiveOrderRow {
                ordinal,
                effective_from: row_from.0,
                effective_to: row_to.map(|date| date.0),
                plan_label: format!("{carrier_name} · {plan_name}"),
                candidate: Candidate {
                    relationship: rule_relationship(relationship),
                    subscriber_birth_date: birth_date.map(|date| date.0),
                    medicaid: is_medicaid == 1,
                    effective_from: row_from.0,
                },
            })
        })?
        .collect()
}

pub fn suggest_coverage_order(
    db: &Db,
    reader: &Reader,
    query: &CoverageOrderQuery,
) -> Result<CoverageOrderSuggestion, CommandError> {
    authorize_read(
        db,
        reader,
        SUGGEST_COVERAGE_ORDER,
        VIEW,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: query.patient_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let suggestion = compute_coverage_order_suggestion(db, query)?;
        commands::audit_read(
            db,
            reader.user_id,
            SUGGEST_COVERAGE_ORDER,
            PATIENT_TABLE,
            query.patient_id,
            Some(query.patient_id),
            ReadOutcome::Success,
        )?;
        Ok::<_, RegistrationError>(suggestion)
    })?)
}

fn compute_coverage_order_suggestion(
    db: &Db,
    query: &CoverageOrderQuery,
) -> Result<CoverageOrderSuggestion, RegistrationError> {
    let (practice_id, _) = active_patient(db, query.patient_id)?;
    let chart_id =
        lists::office_chart_id(db, query.patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
    let incoming_medicaid = plan_is_medicaid(db, query.insurance_plan_id, &practice_id)?;
    let incoming_birth = active_person_birth_date(db, query.subscriber_person_id)?;
    let incoming = Candidate {
        relationship: rule_relationship(query.subscriber_relationship),
        subscriber_birth_date: incoming_birth,
        medicaid: incoming_medicaid,
        effective_from: query.effective_from,
    };
    let active = active_coverages_on(db, &chart_id, query.effective_from)?;
    let active_primary = active
        .iter()
        .find(|row| row.ordinal == CoverageOrdinal::Primary);
    let active_secondary = active
        .iter()
        .find(|row| row.ordinal == CoverageOrdinal::Secondary);
    let Some(compared) = active_primary.or(active_secondary) else {
        return Ok(CoverageOrderSuggestion {
            suggested_ordinal: None,
            reason: None,
            swap_existing_primary_plan_name: None,
        });
    };
    let Some((winner, reason)) = coverage_order::suggested_primary(&compared.candidate, &incoming)
    else {
        return Ok(CoverageOrderSuggestion {
            suggested_ordinal: None,
            reason: None,
            swap_existing_primary_plan_name: None,
        });
    };
    match winner {
        Primary::First => Ok(CoverageOrderSuggestion {
            suggested_ordinal: Some(CoverageOrdinal::Secondary),
            reason: Some(reason),
            swap_existing_primary_plan_name: None,
        }),
        Primary::Second => {
            let swap_name = match (active_primary, active_secondary) {
                (Some(primary), None)
                    if !secondary_overlaps_interval(
                        db,
                        &chart_id,
                        primary.effective_from,
                        primary.effective_to,
                    )? =>
                {
                    Some(primary.plan_label.clone())
                }
                _ => None,
            };
            Ok(CoverageOrderSuggestion {
                suggested_ordinal: Some(CoverageOrdinal::Primary),
                reason: Some(reason),
                swap_existing_primary_plan_name: swap_name,
            })
        }
    }
}

pub fn insurance_plans(db: &Db, reader: &Reader) -> Result<Vec<PlanListing>, CommandError> {
    authorize_read(db, reader, INSURANCE_PLANS, VIEW, ReadTarget::Query)?;
    let mut statement = db.conn().prepare(
        "SELECT insurance_plan.id, insurance_plan.name, carrier.id, carrier.name, \
                insurance_plan.is_medicaid, insurance_plan.plan_kind, \
                insurance_plan.monthly_capitation_cents \
         FROM insurance_plan JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         ORDER BY carrier.name COLLATE NOCASE, insurance_plan.name COLLATE NOCASE, \
                  insurance_plan.id",
    )?;
    let plans = statement
        .query_map([], |row| {
            let kind: String = row.get(5)?;
            Ok(PlanListing {
                insurance_plan_id: row.get(0)?,
                name: row.get(1)?,
                carrier_id: row.get(2)?,
                carrier_name: row.get(3)?,
                is_medicaid: row.get::<_, i64>(4)? == 1,
                plan_kind: PlanKind::parse(&kind).ok_or(rusqlite::Error::InvalidQuery)?,
                monthly_capitation_cents: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(plans)
}

pub fn registration_view(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Option<RegistrationView>, CommandError> {
    authorize_read(
        db,
        reader,
        REGISTRATION_VIEW,
        VIEW,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let found = stored_registration(db, reader.user_id, patient_id)?;
        if found.is_some() {
            commands::audit_read(
                db,
                reader.user_id,
                REGISTRATION_VIEW,
                PATIENT_TABLE,
                patient_id,
                Some(patient_id),
                ReadOutcome::Success,
            )?;
        }
        Ok::<_, RegistrationError>(found)
    })?)
}

fn stored_registration(
    db: &Db,
    user_id: &str,
    patient_id: &str,
) -> Result<Option<RegistrationView>, RegistrationError> {
    let stored = db
        .conn()
        .query_row(
            "SELECT person.id, person.first_name, person.last_name, person.birth_date, \
                    person.mobile_phone, person.email, patient.home_office_id, \
                    patient.recall_interval_months, patient.recall_kind, patient.recall_from, \
                    patient.record_state \
             FROM patient JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1 AND patient.record_state IN (?2, ?3) \
               AND person.record_state = ?2",
            params![patient_id, ACTIVE_RECORD_STATE, MERGED_RECORD_STATE],
            |row| {
                let record_state: String = row.get(10)?;
                Ok((
                    RegistrationView {
                        patient_id: patient_id.to_string(),
                        person_id: row.get(0)?,
                        display_name: display_name(
                            &row.get::<_, String>(1)?,
                            &row.get::<_, String>(2)?,
                        ),
                        birth_date: row.get::<_, Option<SqlDate>>(3)?.map(|date| date.0),
                        mobile_phone: row.get(4)?,
                        email: row.get(5)?,
                        chart_number: None,
                        home_office_id: row.get(6)?,
                        preferred_name: None,
                        sex: None,
                        language: None,
                        interpreter_needed: false,
                        provider_of_record: None,
                        responsible_party: None,
                        coverage: Vec::new(),
                        recall_plan: PatientRecallPlan {
                            interval_months: row.get(7)?,
                            kind: row.get(8)?,
                            from: row.get::<_, Option<SqlDate>>(9)?.map(|date| date.0),
                        },
                        referral: None,
                        incoming_referrals: Vec::new(),
                        outreach_stop: None,
                        communication_preference: None,
                        marketing_consent: None,
                        allowed_actions: Vec::new(),
                        merged_into: None,
                    },
                    record_state,
                ))
            },
        )
        .optional()?;
    let Some((mut view, record_state)) = stored else {
        return Ok(None);
    };
    let parsed_state =
        PatientRecordState::parse(&record_state).unwrap_or(PatientRecordState::EnteredInError);
    if parsed_state == PatientRecordState::Merged {
        view.merged_into = crate::patient_merge::merged_redirect_for(db, patient_id)?;
        return Ok(Some(view));
    }
    view.chart_number = first_chart_number(db, patient_id)?;
    let fields = patients::person_fields(db, patient_id)?;
    view.preferred_name = fields.preferred_name;
    view.sex = fields.sex;
    view.language = fields.language;
    view.interpreter_needed = fields.interpreter_needed;
    view.provider_of_record = fields.provider_of_record;
    let today = local_time::local_today(db, &view.home_office_id)?;
    let minor = view.birth_date.is_some_and(|birth| is_minor(birth, today));
    view.responsible_party = open_responsible_party(db, patient_id, &view.person_id, minor)?;
    view.coverage = coverage_rows(db, patient_id)?;
    view.referral = referral_sources::patient_referral(db, patient_id)?;
    view.incoming_referrals = referrals::patient_incoming_referrals(db, patient_id)?;
    view.outreach_stop = outreach::stop_of(db, patient_id)?;
    view.communication_preference = communication::preference_of(db, patient_id)?;
    view.marketing_consent = communication::marketing_consent_of(db, patient_id)?;
    if permissions::permits_practice_wide(db, user_id, Permission::PatientMerge)? {
        view.allowed_actions = patients::allowed_actions(parsed_state);
    }
    Ok(Some(view))
}

pub(crate) fn open_responsible_party(
    db: &Db,
    patient_id: &str,
    patient_person_id: &str,
    patient_is_minor: bool,
) -> rusqlite::Result<Option<ResponsibleView>> {
    db.conn()
        .query_row(
            "SELECT person.id, person.first_name, person.last_name, person.mobile_phone \
             FROM responsible_party JOIN person ON person.id = responsible_party.person_id \
             WHERE responsible_party.patient_id = ?1 AND responsible_party.effective_to IS NULL",
            [patient_id],
            |row| {
                let person_id: String = row.get(0)?;
                let is_self = person_id == patient_person_id;
                Ok(ResponsibleView {
                    display_name: display_name(
                        &row.get::<_, String>(1)?,
                        &row.get::<_, String>(2)?,
                    ),
                    mobile_phone: row.get(3)?,
                    is_guardian: patient_is_minor && !is_self,
                    is_self,
                    person_id,
                })
            },
        )
        .optional()
}

fn coverage_rows(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<CoverageView>> {
    let mut statement = db.conn().prepare(
        "SELECT coverage.id, coverage.insurance_plan_id, insurance_plan.name, carrier.name, \
                coverage.subscriber_person_id, subscriber.first_name, subscriber.last_name, \
                coverage.subscriber_relationship, coverage.member_id, coverage.group_number, \
                coverage.ordinal, coverage.effective_from, coverage.effective_to, \
                insurance_plan.plan_kind, insurance_plan.monthly_capitation_cents \
         FROM coverage \
         JOIN chart ON chart.id = coverage.chart_id \
         JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         JOIN person AS subscriber ON subscriber.id = coverage.subscriber_person_id \
         WHERE chart.patient_id = ?1 AND chart.role = 'office' \
         ORDER BY coverage.ordinal, coverage.effective_from, coverage.id",
    )?;
    let mut rows = statement
        .query_map([patient_id], |row| {
            let relationship: String = row.get(7)?;
            let ordinal: String = row.get(10)?;
            let kind: String = row.get(13)?;
            Ok(CoverageView {
                coverage_id: row.get(0)?,
                insurance_plan_id: row.get(1)?,
                plan_name: row.get(2)?,
                carrier_name: row.get(3)?,
                plan_kind: PlanKind::parse(&kind).ok_or(rusqlite::Error::InvalidQuery)?,
                monthly_capitation_cents: row.get(14)?,
                subscriber_person_id: row.get(4)?,
                subscriber_name: display_name(&row.get::<_, String>(5)?, &row.get::<_, String>(6)?),
                subscriber_relationship: SubscriberRelationship::parse(&relationship)
                    .ok_or(rusqlite::Error::InvalidQuery)?,
                member_id: row.get(8)?,
                group_number: row.get(9)?,
                ordinal: CoverageOrdinal::parse(&ordinal).ok_or(rusqlite::Error::InvalidQuery)?,
                effective_from: row.get::<_, SqlDate>(11)?.0,
                effective_to: row.get::<_, Option<SqlDate>>(12)?.map(|date| date.0),
                verifications: Vec::new(),
                card_documents: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for coverage in &mut rows {
        coverage.verifications = verifications::verifications_of(db, &coverage.coverage_id)?;
        coverage.card_documents = card_documents_of(db, &coverage.coverage_id)?;
    }
    Ok(rows)
}

fn card_documents_of(db: &Db, coverage_id: &str) -> rusqlite::Result<Vec<CoverageDocumentView>> {
    let mut statement = db.conn().prepare(
        "SELECT coverage_document.id, coverage_document.document_id, coverage_document.side, \
                document.relative_path, document.media_type, coverage_document.scanned_at \
         FROM coverage_document \
         JOIN document ON document.id = coverage_document.document_id \
         WHERE coverage_document.coverage_id = ?1 \
           AND document.status = ?2 \
         ORDER BY coverage_document.scanned_at DESC, coverage_document.id DESC",
    )?;
    statement
        .query_map(params![coverage_id, documents::REGISTERED_STATUS], |row| {
            let side_text: String = row.get(2)?;
            let relative_path: String = row.get(3)?;
            let file_name = relative_path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string();
            Ok(CoverageDocumentView {
                coverage_document_id: row.get(0)?,
                document_id: row.get(1)?,
                side: CoverageCardSide::parse(&side_text).ok_or(rusqlite::Error::InvalidQuery)?,
                file_name,
                media_type: row.get(4)?,
                scanned_at: row.get(5)?,
            })
        })?
        .collect()
}
