use std::collections::BTreeSet;

use chrono::{
    DateTime, Datelike, Days, Duration, FixedOffset, Months, NaiveDate, NaiveTime, TimeZone, Utc,
    Weekday,
};
use rusqlite::params;

use crate::benefit_year;
use crate::charges;
use crate::chart_events::{self, NewEvent, StreamType};
use crate::chart_state;
use crate::claims::{self, ClaimAllocation, InsurerPaymentMethod, NewClaim, NewInsuranceReceipt};
use crate::clinical::{self, AnatomicalTargetInput, CompletedProcedure, RecordedFinding};
use crate::commands::{self, CommandError, CommandRequest, Reader};
use crate::dates::{SqlInstant, add_business_days, date_text};
use crate::db::Db;
use crate::documents::{self, DocumentKind};
use crate::finding_types::{AlloyGrade, FindingType, Material, MissingReason};
use crate::forms::{self, HipaaRefusal, HipaaRefusalReason};
use crate::history::{
    self, AllergyAction, EntryDetails, HistoryAction, HistoryKind, ReviewDetails,
};
use crate::ids::new_ulid;
use crate::imports::{self, HistoricalClaim};
use crate::integrations::{self, IntegrationKind};
use crate::journal;
use crate::lab_cases::{self, ImpressionMethod, LabCaseAdvance, NewLabCase};
use crate::local_time::{self, LocalRange, LocalTimeError};
use crate::messaging;
use crate::notes::{self, NewRevision, NoteSignature, RevisionDetails};
use crate::organization::{self, ProviderRole};
use crate::patients::{self, NewPatient, NewPerson, NewResponsibleParty, PersonDetails, Sex};
use crate::perio::{self, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use crate::permissions::{Access, FRONT_DESK_TEMPLATE, OWNER_TEMPLATE, Permission};
use crate::plans::{
    self, AppointmentItem, Attachment, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem,
};
use crate::predeterminations::{self, NewPredeterminationRequest};
use crate::prescriptions::{self, NewPrescription};
use crate::receipts::{self, NewAllocation, NewReceipt, Tender};
use crate::registration::{self, CoverageOrdinal, NewCoverage, SubscriberRelationship};
use crate::reports::{self, DepositKind, NewDeposit};
use crate::schedule::{
    self, AppointmentConfirmation, AppointmentStatus, NewAppointment, ResourceSegment,
};
use crate::sha256::sha256_hex;
use crate::visit_state::flow_column;

pub const DEMO_PRACTICE_ID: &str = "01JD0000000000000000000001";
pub const DEMO_BUILDING_ID: &str = "01JD0000000000000000000002";
pub const DEMO_OFFICE_ID: &str = "01JD0000000000000000000003";
pub const DEMO_USER_ID: &str = "01JD0000000000000000000010";
pub const DEMO_USER_LOGIN: &str = "frontdesk";
const OWNER_USER_ID: &str = "01JD0000000000000000000013";
pub const DEMO_BILLING_USER_ID: &str = "01JD0000000000000000000014";
pub const DEMO_MANAGER_USER_ID: &str = "01JD0000000000000000000015";
pub const DEMO_STOCK_FRONT_DESK_USER_ID: &str = "01JD0000000000000000000016";
const CLINICIAN_USER_ID: &str = "01JD0000000000000000000012";
const HYGIENIST_USER_ID: &str = "01JD0000000000000000000017";
const EXPANDED_FUNCTION_USER_ID: &str = "01JD0000000000000000000018";
const BILLING_TEMPLATE: &str = "bil";
const MANAGER_TEMPLATE: &str = "om";
const DENTIST_TEMPLATE: &str = "dds";
const CHART_VIEW_PERMISSION: &str = "chart.view";
const CHART_VIEW_REASON: &str = "Demo chart screen";
const CHART_RECORD_PERMISSION: &str = "chart.record";
const CHART_RECORD_REASON: &str = "Demo chart record";
const NINE_YEAR_OLD: (&str, &str) = ("Theo", "Lindqvist");
const NINE_YEARS: i32 = 9;
const FULL_PICTURE_PATIENT_NAME: (&str, &str) = ("Marisol", "Vega");
const ADULT_YEARS: i32 = 38;
const FULL_PICTURE_MEMBER_ID: &str = "CG-5530917";
const FULL_PICTURE_GROUP_NUMBER: &str = "GRP-2208";
const FULL_PICTURE_CARRIER: usize = 1;
const FULL_PICTURE_ANNUAL_MAX_CENTS: i64 = 452_000;
const FULL_PICTURE_DEDUCTIBLE_CENTS: i64 = 5_000;
const FULL_PICTURE_COINSURANCE_PERCENT: i64 = 80;
const FULL_PICTURE_FIRST_EXAM_MONTHS_AGO: u32 = 9;
const FULL_PICTURE_LAST_EXAM_WEEKS_AGO: u64 = 2;
const FULL_PICTURE_BENEFIT_YEAR_START_MONTH: u32 = 1;
const RECALL_DUE_IN_WEEKS: u64 = 3;
const HISTORY_REVIEW_MONTHS_AGO: u32 = 3;
const SIGNED_NOTE_WEEKS_AGO: u64 = 3;
const SEED_MOMENT_HOUR: u32 = 17;
const ALLERGEN: &str = "Penicillin";
const ALLERGY_REACTION: &str = "Rash";
const MEDICATION: &str = "Lisinopril";
const MEDICATION_DOSE: &str = "10 mg daily";
const SIGNED_NOTE_TOOTH: &str = "14";
const SIGNED_NOTE_BODY: &str =
    "Tooth 14 occlusal amalgam sound on recheck. No sensitivity to cold. Continue to monitor.";
const TODAY_NOTE_BODY: &str =
    "Patient arrived for crown prep. Blood pressure reviewed before anaesthetic.";
const FULL_PICTURE_CONDITION: &str = "Hypertension";
const FULL_PICTURE_CONDITION_DETAIL: &str = "Controlled with medication";
const TEEN_WITH_PRIMARY_TEETH: (&str, &str) = ("Noor", "Abdelrahman");
const TEEN_CHART_NUMBER: &str = "C-1010";
const TEEN_YEARS: i32 = 14;
const SHOW_PRIMARY_TEETH_KEY: &str = "demo-show-primary-teeth";
const RETAINER_CODE: &str = "01JD0000000000000000000061";
const PONTIC_CODE: &str = "01JD0000000000000000000062";
const EXTRACTION_CODE: &str = "01JD0000000000000000000063";
const QUADRANT_CODE: &str = "01JD0000000000000000000064";
const MOUTH_CODE: &str = "01JD0000000000000000000065";
const ROOT_CANAL_CODE: &str = "01JD0000000000000000000066";
const SCALING_CODE: &str = "01JD0000000000000000000067";
const PROPHY_CODE: &str = "01JD0000000000000000000068";
const CROWN_CODE: &str = "01JD0000000000000000000069";
const BUILDUP_CODE: &str = "01JD0000000000000000000070";
const RETIRING_CODE: &str = "01JD0000000000000000000071";
const NEXT_EDITION_CODE: &str = "01JD0000000000000000000072";
const EXAM_CODE: &str = "01JD0000000000000000000073";
const BITEWINGS_CODE: &str = "01JD0000000000000000000074";
const FULL_MOUTH_CODE: &str = "01JD0000000000000000000075";
const COMPOSITE_CODE: &str = "01JD0000000000000000000076";
const COMPOSITE_CDT: &str = "D2392";
const COMPOSITE_DESCRIPTION: &str = "resin-based composite, two surfaces, posterior";
const COMPOSITE_OFFICE_FEE_CENTS: i64 = 18_740;
const NEW_PATIENT_EXAM_CODE: &str = "01JD0000000000000000000077";
const NEW_PATIENT_EXAM_CDT: &str = "D0150";
const NEW_PATIENT_EXAM_DESCRIPTION: &str =
    "Comprehensive oral evaluation - new or established patient";
const NEW_PATIENT_EXAM_FEE_CENTS: i64 = 12_500;
const CHILD_PROPHY_CODE: &str = "01JD0000000000000000000078";
const CHILD_PROPHY_CDT: &str = "D1120";
const CHILD_PROPHY_DESCRIPTION: &str = "Prophylaxis, child";
const CHILD_PROPHY_FEE_CENTS: i64 = 8_500;
const SEALANT_CODE: &str = "01JD0000000000000000000079";
const SEALANT_CDT: &str = "D1351";
const SEALANT_DESCRIPTION: &str = "Sealant - per tooth";
const SEALANT_FEE_CENTS: i64 = 5_500;
const MEMBERSHIP_CODE: &str = "01JD0000000000000000000080";
const MEMBERSHIP_CDT: &str = "MEMB";
const MEMBERSHIP_DESCRIPTION: &str = "Membership plan annual fee";
const MEMBERSHIP_FEE_CENTS: i64 = 34_900;
const SRP_CODE: &str = "01JD0000000000000000000086";
const SRP_CDT: &str = "D4341";
const SRP_DESCRIPTION: &str = "Periodontal root planing - four or more teeth per quadrant";
const SRP_FEE_CENTS: i64 = 28_500;
const SRP_ALLOWED_FEE_CENTS: i64 = 22_000;
const PERIO_MAINTENANCE_CODE: &str = "01JD0000000000000000000088";
const PERIO_MAINTENANCE_CDT: &str = "D4910";
const PERIO_MAINTENANCE_DESCRIPTION: &str = "Periodontal maintenance";
const PERIO_MAINTENANCE_FEE_CENTS: i64 = 15_500;
const PERIO_MAINTENANCE_ALLOWED_FEE_CENTS: i64 = 13_000;
const SCALING_ALLOWED_FEE_CENTS: i64 = 20_000;
const SMILE_CLUB_SCHEDULE_ID: &str = "01JD0000000000000000000084";
const SMILE_CLUB_PLAN_ID: &str = "01JD0000000000000000000085";
const SMILE_CLUB_NAME: &str = "Smile Club";
const SMILE_CLUB_DISCOUNT_PERCENT: i64 = 20;
const COMPOSITE_PLAN_FEE_CENTS: i64 = 17_150;
const COMPOSITE_ALLOWED_FEE_CENTS: i64 = 16_330;
const COMPOSITE_PATIENT: usize = 12;
const COMPOSITE_MEMBER_ID: &str = "DL-3302392";
const COMPOSITE_PLAN_NAME: &str = "PPO composite";
const PPO_50_PLAN_NAME: &str = "PPO 50";
const PPO_80_MAX_PLAN_NAME: &str = "PPO 80 Max";
const PPO_80_MAX_DEDUCTIBLE_CENTS: i64 = 5_000;
const PPO_80_MAX_ANNUAL_MAX_CENTS: i64 = 150_000;
const CROWN_FIRST_EDITION_YEAR: i32 = 2000;
const CROWN_LIMIT_WINDOW_MONTHS: i64 = 120;
const FULL_MOUTH_MONTHS_BEFORE_RECALL_VISIT: u32 = 26;
const ALLOWED_SCHEDULE_ID: &str = "01JD0000000000000000000082";
const ALLOWED_SCHEDULE_NAME: &str = "Delta PPO allowed";
const COMPOSITE_PLAN_SCHEDULE_ID: &str = "01JD0000000000000000000083";
const COMPOSITE_PLAN_SCHEDULE_NAME: &str = "Composite plan fee";
const TREATING_NPI: &str = "1234567890";
const BILLING_NPI: &str = "0987654321";
const TAX_ID: &str = "84-1234567";
const CLAIMS_TOOTH: &str = "14";
const BUILDUP_SURFACES: &str = "MO";
const CLAIMS_MEMBER_ID: &str = "DL-1048213";
const SCRUB_MEMBER_ID: &str = "DL-2206518";
const SCRUB_TOOTH: &str = "8";
const SCRUB_AGED_TOOTH: &str = "30";
const ACKNOWLEDGED_CLAIM_MEMBER_ID: &str = "DL-4491082";
const ACKNOWLEDGED_CLAIM_TOOTH: &str = "19";
const ACKNOWLEDGED_CLAIM_SERVICE_MONTHS_AGO: u32 = 2;
const ACKNOWLEDGED_CLAIM_DAYS_AGO: u64 = 7;
const ACKNOWLEDGED_CLAIM_REFERENCE: &str = "ACK-DEMO-1030";
const FILING_LIMIT_DAYS: i64 = 90;
const PREDETERMINATION_TURNAROUND_DAYS: i64 = 14;
const PREDET_OVERDUE_PATIENT: usize = 10;
const PREDET_PENDING_PATIENT: usize = 11;
const PREDET_OVERDUE_DAYS_AGO: u64 = 20;
const PREDET_PENDING_DAYS_AGO: u64 = 5;
const PREDET_OVERDUE_MEMBER_ID: &str = "DL-5510110";
const PREDET_PENDING_MEMBER_ID: &str = "DL-5510120";
const PREDET_OVERDUE_TOOTH: &str = "14";
const PREDET_PENDING_TOOTH: &str = "19";
const AGED_PROCEDURE_DAYS: u64 = 197;
const COVERAGE_LEAD_DAYS: u64 = 3;
const CLAIMS_GROUP_NUMBER: &str = "GRP-4471";
const RECALL_INTERVAL_MONTHS: u32 = 6;
const RECALL_HISTORY: [(usize, u32); 4] = [(18, 9), (19, 7), (20, 2), (16, 9)];
const UNIVERSAL: &str = "universal";
const DEMO_CODE_EDITION_YEAR: i32 = 2026;
const OFFICE_CHART_ROLE: &str = "office";
const PLAN_LABEL: &str = "Current visit";
const REFERRED_TOOTH: &str = "32";
const LAB_CASE_TOOTH: &str = "20";
const LAB_CASE_LAB: &str = "Dental Arts";
const LAB_CASE_PHONE: &str = "312-555-0142";
const LAB_CASE_TURNAROUND_DAYS: i64 = 10;
const LAB_CASE_MATERIAL: &str = "Zirconia";
const LAB_CASE_SHADE: &str = "A2";
const LAB_CASE_SENT_DAYS_AGO: u64 = 10;
const LAB_CASE_DUE_DAYS_AGO: u64 = 3;
const LAB_CASE_RECEIVED_DAYS_AGO: u64 = 4;
const STALLED_LAB_PATIENT: usize = 26;
const UNINVOICED_LAB_PATIENT: usize = 27;
const INVOICED_LAB_PATIENT: usize = 28;
const STALLED_LAB_TOOTH: &str = "14";
const UNINVOICED_LAB_TOOTH: &str = "30";
const INVOICED_LAB_TOOTH: &str = "3";
const STALLED_LAB_BUSINESS_DAYS_AGO: u32 = 6;
const UNINVOICED_LAB_SENT_DAYS_AGO: u64 = 35;
const UNINVOICED_LAB_RECEIVED_DAYS_AGO: u64 = 20;
const INVOICED_LAB_SENT_DAYS_AGO: u64 = 12;
const INVOICED_LAB_RECEIVED_DAYS_AGO: u64 = 2;
const INVOICED_LAB_CENTS: i64 = 42_000;
const INVOICED_LAB_NUMBER: &str = "DA-4109";
const LATE_BRIDGE_PATIENT: usize = 32;
const LATE_BRIDGE_PHONE: &str = "312-555-0199";
const LATE_BRIDGE_TEETH: [&str; 3] = ["12", "13", "14"];
const LATE_BRIDGE_SHIPPED_DAYS_AGO: u64 = 1;
const CURRENT_PHASE: i64 = 1;

const CARRIERS: [&str; 5] = ["Delta", "Cigna", "MetLife", "Aetna", "Guardian"];
const REFERRAL_SOURCES: [&str; 5] = [
    "Existing patient",
    "Another dentist",
    "Google",
    "Insurance directory",
    "Walk-by",
];
const PLAN_NAMES: [&str; 2] = ["PPO", "HMO"];
const MEDICAID_CARRIER_NAME: &str = "Illinois Medicaid";
const MEDICAID_PLAN_NAME: &str = "Dental";
const DHMO_SCHEDULE_ID: &str = "01JD0000000000000000000087";
const DHMO_SCHEDULE_NAME: &str = "DeltaCare USA DHMO";
const DHMO_CARRIER_NAME: &str = "DeltaCare USA";
const DHMO_PLAN_NAME: &str = "DHMO";
const DHMO_CAPITATION_CENTS: i64 = 1_850;
const DHMO_CROWN_COPAY_CENTS: i64 = 25_000;
const SEED_COMMAND_ID: &str = "01JD0000000000000000000011";
const SEED_OPERATION: &str = "seed_demo";
pub const TIMEZONE: &str = "America/Chicago";
const EFFECTIVE_FROM: &str = "2000-01-01";
const OPENS: &str = "08:00";
const LUNCH_STARTS: &str = "12:00";
const LUNCH_ENDS: &str = "13:00";
const CLOSES: &str = "17:00";
const EMERGENCY_ZONE_STARTS: &str = "16:00";
const EMERGENCY_ZONE_ENDS: &str = "16:40";
pub const SAMPLE_OPEN_WEEKDAYS: [Weekday; 5] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
];
pub const EVERY_WEEKDAY: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];
const DAYS_IN_WEEK: u64 = 7;
const CHART_NUMBER_SOURCE: &str = "demo";
const CHART_NUMBER_ENTITY: &str = "chart_number";
const BOOKED_BY_REQUEST_HASH: &str = "demo";

#[derive(Debug)]
pub enum DemoError {
    AlreadySeeded,
    Command(CommandError),
    LocalTime(LocalTimeError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for DemoError {
    fn from(failure: rusqlite::Error) -> Self {
        DemoError::Database(failure)
    }
}

impl From<CommandError> for DemoError {
    fn from(failure: CommandError) -> Self {
        DemoError::Command(failure)
    }
}

impl From<LocalTimeError> for DemoError {
    fn from(failure: LocalTimeError) -> Self {
        DemoError::LocalTime(failure)
    }
}

impl From<schedule::BookingError> for DemoError {
    fn from(failure: schedule::BookingError) -> Self {
        DemoError::Command(failure.into())
    }
}

#[derive(Debug, Clone, Copy)]
enum Chair {
    One,
    Two,
    Three,
    Four,
}

const CHAIRS: [Chair; 4] = [Chair::One, Chair::Two, Chair::Three, Chair::Four];
const SURGERY_CHAIR: Chair = Chair::Two;

impl Chair {
    fn id(self) -> &'static str {
        match self {
            Chair::One => "01JD0000000000000000000041",
            Chair::Two => "01JD0000000000000000000042",
            Chair::Three => "01JD0000000000000000000043",
            Chair::Four => "01JD0000000000000000000044",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Chair::One => "Op 1",
            Chair::Two => "Op 2",
            Chair::Three => "Op 3",
            Chair::Four => "Op 4",
        }
    }
}

pub struct DemoRoleUser {
    pub template: &'static str,
    pub user_id: &'static str,
    pub user_name: &'static str,
    pub purpose: &'static str,
}

impl DemoRoleUser {
    fn is_new_user(&self) -> bool {
        ![
            DEMO_STOCK_FRONT_DESK_USER_ID,
            CLINICIAN_USER_ID,
            DEMO_BILLING_USER_ID,
            DEMO_MANAGER_USER_ID,
            OWNER_USER_ID,
        ]
        .contains(&self.user_id)
    }
}

pub const DEMO_ROLE_USERS: &[DemoRoleUser] = &[
    DemoRoleUser {
        template: FRONT_DESK_TEMPLATE,
        user_id: DEMO_STOCK_FRONT_DESK_USER_ID,
        user_name: "Stock Front Desk",
        purpose: "Books and checks in visits and takes payments.",
    },
    DemoRoleUser {
        template: DENTIST_TEMPLATE,
        user_id: CLINICIAN_USER_ID,
        user_name: "Dr. Naomi Abernathy",
        purpose: "Charts, plans treatment, signs notes and corrects any chart entry.",
    },
    DemoRoleUser {
        template: "hyg",
        user_id: HYGIENIST_USER_ID,
        user_name: "Hannah Brooks, RDH",
        purpose: "Books, charts, records perio and signs notes.",
    },
    DemoRoleUser {
        template: "ef",
        user_id: EXPANDED_FUNCTION_USER_ID,
        user_name: "Luis Ortega, RDH",
        purpose: "Charts and signs notes. Does not book.",
    },
    DemoRoleUser {
        template: "ast",
        user_id: "01JD0000000000000000000019",
        user_name: "Dental Assistant",
        purpose: "Charts and writes notes for the dentist to sign.",
    },
    DemoRoleUser {
        template: BILLING_TEMPLATE,
        user_id: DEMO_BILLING_USER_ID,
        user_name: "Billing",
        purpose: "Claims, insurance payments and the ledger. Sees the schedule, cannot book.",
    },
    DemoRoleUser {
        template: "tc",
        user_id: "01JD0000000000000000000020",
        user_name: "Treatment Coordinator",
        purpose: "Reads the chart, writes treatment plans and books.",
    },
    DemoRoleUser {
        template: MANAGER_TEMPLATE,
        user_id: DEMO_MANAGER_USER_ID,
        user_name: "Office Manager",
        purpose: "Deposits, reversals, closing the books, reports and users.",
    },
    DemoRoleUser {
        template: OWNER_TEMPLATE,
        user_id: OWNER_USER_ID,
        user_name: "Owner",
        purpose: "Setup, users, audit and reports, plus read access to schedule, chart and notes.",
    },
    DemoRoleUser {
        template: "acc",
        user_id: "01JD0000000000000000000021",
        user_name: "Outside Accountant",
        purpose: "Reads the ledger and reports. No schedule or chart.",
    },
    DemoRoleUser {
        template: "it",
        user_id: "01JD0000000000000000000022",
        user_name: "Technical Support",
        purpose: "Office setup only. Sees no patient and has no screen yet.",
    },
];

const DENTIST_ID: &str = "01JD0000000000000000000030";

#[derive(Debug, Clone, Copy)]
enum Hygienist {
    First,
    Second,
    Third,
}

const HYGIENISTS: [Hygienist; 3] = [Hygienist::First, Hygienist::Second, Hygienist::Third];

impl Hygienist {
    fn id(self) -> &'static str {
        match self {
            Hygienist::First => "01JD0000000000000000000031",
            Hygienist::Second => "01JD0000000000000000000032",
            Hygienist::Third => "01JD0000000000000000000033",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Hygienist::First => "Hannah Brooks, RDH",
            Hygienist::Second => "Luis Ortega, RDH",
            Hygienist::Third => "Mei Tanaka, RDH",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Hygiene,
    Restorative,
    CrownEndo,
    NewPatient,
    Emergency,
    SurgicalExtraction,
}

const KINDS: [Kind; 6] = [
    Kind::Hygiene,
    Kind::Restorative,
    Kind::CrownEndo,
    Kind::NewPatient,
    Kind::Emergency,
    Kind::SurgicalExtraction,
];

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Kind::Hygiene => "01JD0000000000000000000051",
            Kind::Restorative => "01JD0000000000000000000052",
            Kind::CrownEndo => "01JD0000000000000000000053",
            Kind::NewPatient => "01JD0000000000000000000054",
            Kind::Emergency => "01JD0000000000000000000055",
            Kind::SurgicalExtraction => "01JD0000000000000000000056",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Hygiene => "Hygiene / recall",
            Kind::Restorative => "Restorative",
            Kind::CrownEndo => "Crown / endo",
            Kind::NewPatient => "New patient / exam",
            Kind::Emergency => "Emergency",
            Kind::SurgicalExtraction => "Surgical extraction",
        }
    }

    fn tint(self) -> &'static str {
        match self {
            Kind::Hygiene => "#e6f4f1",
            Kind::Restorative => "#e8eefc",
            Kind::CrownEndo => "#efeafd",
            Kind::NewPatient => "#fdf3e2",
            Kind::Emergency => "#fde8ea",
            Kind::SurgicalExtraction => "#efeafd",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Outcome {
    Booked,
    Confirmed,
    LeftMessage,
    NoShow,
    Completed,
}

impl Outcome {
    fn event_type(self) -> Option<&'static str> {
        match self {
            Outcome::Booked => None,
            Outcome::Confirmed => Some(AppointmentConfirmation::Confirmed.as_str()),
            Outcome::LeftMessage => Some(AppointmentConfirmation::LeftMessage.as_str()),
            Outcome::NoShow => Some(AppointmentStatus::NoShow.as_str()),
            Outcome::Completed => Some(AppointmentStatus::Completed.as_str()),
        }
    }
}

type Times = (&'static str, &'static str);

#[derive(Debug, Clone, Copy)]
struct Visit {
    patient: usize,
    chair: Chair,
    kind: Kind,
    visit: Times,
    dentist: Option<Times>,
    hygienist: Option<Hygienist>,
    outcome: Outcome,
    asap: bool,
}

const fn treatment(
    patient: usize,
    chair: Chair,
    kind: Kind,
    visit: Times,
    outcome: Outcome,
) -> Visit {
    Visit {
        patient,
        chair,
        kind,
        visit,
        dentist: Some(visit),
        hygienist: None,
        outcome,
        asap: false,
    }
}

const fn hygiene(
    patient: usize,
    chair: Chair,
    hygienist: Hygienist,
    visit: Times,
    exam: Times,
    outcome: Outcome,
) -> Visit {
    Visit {
        patient,
        chair,
        kind: Kind::Hygiene,
        visit,
        dentist: Some(exam),
        hygienist: Some(hygienist),
        outcome,
        asap: false,
    }
}

const fn urgent(visit: Visit) -> Visit {
    Visit {
        asap: true,
        ..visit
    }
}

const PATIENTS: [(&str, &str, Option<&str>); 34] = [
    ("Marisol", "Vega", Some("C-1001")),
    ("Theo", "Lindqvist", Some("C-1002")),
    ("Priya", "Nandakumar", Some("C-1003")),
    ("Owen", "Mbeki", Some("C-1004")),
    ("Beatrix", "Hollis", Some("C-1005")),
    ("Dmitri", "Kowalczyk", Some("C-1006")),
    ("Yuki", "Fernsby", Some("C-1007")),
    ("Amara", "Castellanos", Some("C-1008")),
    ("Jasper", "Quill", None),
    ("Noor", "Abdelrahman", Some("C-1010")),
    ("Colm", "Reardon", Some("C-1011")),
    ("Imani", "Whitcomb", Some("C-1012")),
    ("Felix", "Okonkwo-Bell", Some("C-1013")),
    ("Sunniva", "Haugen", Some("C-1014")),
    ("Rafael", "Delacroix", Some("C-1015")),
    ("Wren", "Ashdown", None),
    ("Tobias", "Marchetti", Some("C-1017")),
    ("Leilani", "Kahale", None),
    ("Odette", "Brandvold", Some("C-1019")),
    ("Perrin", "Kessler", Some("C-1020")),
    ("Lowell", "Ahern", Some("C-1021")),
    ("Hana", "Whitfield", Some("C-1022")),
    ("Calla", "Pemberton", Some("C-1023")),
    ("Ingrid", "Solheim", Some("C-1024")),
    ("Cedric", "Ashby-Lund", Some("C-1025")),
    ("Soren", "Vale", Some("C-1026")),
    ("Nia", "Calder", Some("C-1027")),
    ("Elspeth", "Bramwell", Some("C-1028")),
    ("Gideon", "Harrow", Some("C-1029")),
    ("Cora", "Kovacs", Some("C-1030")),
    ("Dara", "Pellegrin", Some("C-1031")),
    ("Elena", "Rivera", Some("C-1032")),
    ("Maren", "Solberg", Some("C-1033")),
    ("Linnea", "Sorensen", Some("C-1034")),
];
const MIGRATED_PATIENT: usize = 33;

const TODAY: [Visit; 15] = [
    treatment(
        0,
        Chair::One,
        Kind::CrownEndo,
        ("08:00", "09:15"),
        Outcome::Confirmed,
    ),
    hygiene(
        1,
        Chair::Three,
        Hygienist::First,
        ("08:30", "09:30"),
        ("09:15", "09:25"),
        Outcome::Confirmed,
    ),
    hygiene(
        2,
        Chair::Four,
        Hygienist::Second,
        ("09:00", "10:00"),
        ("09:25", "09:35"),
        Outcome::Confirmed,
    ),
    hygiene(
        3,
        Chair::Two,
        Hygienist::Third,
        ("09:00", "10:00"),
        ("09:35", "09:45"),
        Outcome::LeftMessage,
    ),
    treatment(
        4,
        Chair::One,
        Kind::CrownEndo,
        ("09:45", "11:00"),
        Outcome::Confirmed,
    ),
    hygiene(
        5,
        Chair::Three,
        Hygienist::First,
        ("10:15", "11:15"),
        ("11:00", "11:10"),
        Outcome::NoShow,
    ),
    hygiene(
        6,
        Chair::Four,
        Hygienist::Second,
        ("10:30", "11:30"),
        ("11:10", "11:20"),
        Outcome::LeftMessage,
    ),
    urgent(treatment(
        7,
        Chair::Two,
        Kind::Emergency,
        ("11:20", "12:00"),
        Outcome::Booked,
    )),
    treatment(
        8,
        Chair::One,
        Kind::NewPatient,
        ("13:00", "13:50"),
        Outcome::Confirmed,
    ),
    hygiene(
        9,
        Chair::Three,
        Hygienist::First,
        ("13:15", "14:15"),
        ("14:00", "14:10"),
        Outcome::Confirmed,
    ),
    hygiene(
        10,
        Chair::Four,
        Hygienist::Second,
        ("13:30", "14:30"),
        ("14:10", "14:20"),
        Outcome::Booked,
    ),
    treatment(
        11,
        Chair::One,
        Kind::Restorative,
        ("14:20", "15:30"),
        Outcome::Booked,
    ),
    hygiene(
        12,
        Chair::Three,
        Hygienist::First,
        ("14:45", "15:45"),
        ("15:30", "15:40"),
        Outcome::Booked,
    ),
    treatment(
        13,
        Chair::Two,
        Kind::Restorative,
        ("15:45", "16:45"),
        Outcome::LeftMessage,
    ),
    hygiene(
        14,
        Chair::Four,
        Hygienist::Second,
        ("16:00", "17:00"),
        ("16:45", "16:55"),
        Outcome::Booked,
    ),
];

const TOMORROW: [Visit; 7] = [
    hygiene(
        3,
        Chair::Three,
        Hygienist::First,
        ("08:00", "09:00"),
        ("08:20", "08:30"),
        Outcome::Confirmed,
    ),
    treatment(
        15,
        Chair::Two,
        Kind::Restorative,
        ("09:00", "10:00"),
        Outcome::Booked,
    ),
    hygiene(
        16,
        Chair::Four,
        Hygienist::Second,
        ("09:30", "10:30"),
        ("10:00", "10:10"),
        Outcome::LeftMessage,
    ),
    treatment(
        6,
        Chair::One,
        Kind::CrownEndo,
        ("10:30", "11:30"),
        Outcome::Booked,
    ),
    treatment(
        17,
        Chair::Two,
        Kind::NewPatient,
        ("13:00", "13:45"),
        Outcome::Booked,
    ),
    hygiene(
        10,
        Chair::Three,
        Hygienist::First,
        ("13:30", "14:30"),
        ("14:00", "14:10"),
        Outcome::Booked,
    ),
    treatment(
        LATE_BRIDGE_PATIENT,
        Chair::One,
        Kind::CrownEndo,
        ("14:30", "15:30"),
        Outcome::Confirmed,
    ),
];

const BLOCKOUT_CHAIR: Chair = Chair::Four;
const BLOCKOUT: Times = ("15:00", "16:00");
const HISTORY_PATIENT: usize = 15;
const REACTIVATION_PATIENT: usize = 18;
const REACTIVATION_MONTHS_AGO: u32 = 27;
const REACTIVATION_RADIOGRAPH_MONTHS_AGO: u32 = 29;
const REACTIVATION_RADIOGRAPH_FILE: &str = "bitewings.png";
const REACTIVATION_RADIOGRAPH_MEDIA_TYPE: &str = "image/png";
pub const DEMO_RADIOGRAPH_BYTES: &[u8] = b"\x89PNG\r\n\x1a\ndemo-radiograph";
const REACTIVATION_WALK_DAYS: u64 = 6;
const REACTIVATION_TOOTH: &str = "3";
const REACTIVATION_PLAN_TOOTH: &str = "4";
const REACTIVATION_PLAN_LABEL: &str = "Open crown buildup";
const MARISOL_PATIENT: usize = 0;
const DMITRI_PATIENT: usize = 5;
const PAST_PERIO_PATIENT: usize = 17;
const MONEY_PATIENT: usize = 21;
const CLAIMS_PATIENT: usize = 22;
const DAY_END_PATIENT: usize = 23;
const SCRUB_PATIENT: usize = 24;
const SOREN_VALE: usize = 25;
const NIA_CALDER: usize = 26;
const ELSPETH_BRAMWELL: usize = 27;
const GIDEON_HARROW: usize = 28;
const ACKNOWLEDGED_CLAIM_PATIENT: usize = 29;
const GOOD_FAITH_PATIENT: usize = 30;
const GOOD_FAITH_PATIENT_NAME: (&str, &str) = ("Dara", "Pellegrin");
const GOOD_FAITH_PATIENT_YEARS: i32 = 44;
const GOOD_FAITH_VISIT_DAYS_AHEAD: u64 = 6;
const GOOD_FAITH_VISIT_TIMES: Times = ("14:30", "15:30");
const GOOD_FAITH_PLAN_LABEL: &str = "Crown and root canal";
const GOOD_FAITH_CROWN_TOOTH: &str = "18";
const GOOD_FAITH_BUILDUP_TOOTH: &str = "18";
const GOOD_FAITH_ROOT_CANAL_TOOTH: &str = "30";
const HYGIENE_RATE_SAMPLES: [(usize, Hygienist, Option<Hygienist>); 4] = [
    (SOREN_VALE, Hygienist::First, Some(Hygienist::Second)),
    (NIA_CALDER, Hygienist::Second, Some(Hygienist::Third)),
    (ELSPETH_BRAMWELL, Hygienist::Third, None),
    (GIDEON_HARROW, Hygienist::First, Some(Hygienist::First)),
];
const YESTERDAY_PAYER_PATIENT: usize = 20;
const YESTERDAY_CASH_CENTS: i64 = 6_000;
const STANDARD_SCHEDULE_ID: &str = "01JD0000000000000000000081";
const STANDARD_SCHEDULE_NAME: &str = "Standard";
const MONEY_CHARGE_CODE_FEE_CENTS: i64 = 73_250;
const MONEY_TOOTH: &str = "30";
const DAY_END_ALLOWED_CENTS: i64 = 118_000;
const DAY_END_WRITE_OFF_CENTS: i64 = 27_000;
const DAY_END_INSURER_CENTS: i64 = 90_000;
const DAY_END_PATIENT_CENTS: i64 = 28_000;
const DAY_END_CASH_CENTS: i64 = 20_000;
const DAY_END_MISTAKEN_CENTS: i64 = 10_000;
const DAY_END_REFUND_CENTS: i64 = 5_000;
const DAY_END_REFUND_REASON: &str = "Overpaid at the desk";
const DAY_END_CARD_DEPOSIT_CENTS: i64 = MONEY_CHARGE_CODE_FEE_CENTS;
const DAY_END_BANK_DEPOSIT_CENTS: i64 = 76_750;
const DAY_END_DEPOSIT_REASON: &str = "Insurer check held for the next bank run";
const UNAPPLY_REASON: &str = "Insurance paid the full allowed amount";
const HISTORY_KINDS: [(&str, &str); 7] = [
    (PROPHY_CODE, "prophy"),
    (CHILD_PROPHY_CODE, "prophy"),
    (SCALING_CODE, "srp"),
    (SRP_CODE, "srp"),
    (EXAM_CODE, "exam"),
    (BITEWINGS_CODE, "bitewings"),
    (FULL_MOUTH_CODE, "full_mouth"),
];
const FEES: [(&str, i64); 22] = [
    (RETAINER_CODE, 105_000),
    (PONTIC_CODE, 98_000),
    (EXTRACTION_CODE, 21_000),
    (QUADRANT_CODE, 29_500),
    (MOUTH_CODE, 35_000),
    (ROOT_CANAL_CODE, MONEY_CHARGE_CODE_FEE_CENTS),
    (SCALING_CODE, 24_000),
    (SRP_CODE, SRP_FEE_CENTS),
    (PERIO_MAINTENANCE_CODE, PERIO_MAINTENANCE_FEE_CENTS),
    (PROPHY_CODE, 11_500),
    (CHILD_PROPHY_CODE, CHILD_PROPHY_FEE_CENTS),
    (SEALANT_CODE, SEALANT_FEE_CENTS),
    (CROWN_CODE, 145_000),
    (BUILDUP_CODE, 35_000),
    (RETIRING_CODE, 12_500),
    (NEXT_EDITION_CODE, 12_500),
    (EXAM_CODE, 6_500),
    (BITEWINGS_CODE, 4_500),
    (FULL_MOUTH_CODE, 14_000),
    (COMPOSITE_CODE, COMPOSITE_OFFICE_FEE_CENTS),
    (NEW_PATIENT_EXAM_CODE, NEW_PATIENT_EXAM_FEE_CENTS),
    (MEMBERSHIP_CODE, MEMBERSHIP_FEE_CENTS),
];
const ALLOWED_FEES: [(&str, i64); 8] = [
    (CROWN_CODE, 118_000),
    (BUILDUP_CODE, 28_500),
    (RETIRING_CODE, 10_000),
    (NEXT_EDITION_CODE, 10_000),
    (COMPOSITE_CODE, COMPOSITE_ALLOWED_FEE_CENTS),
    (SCALING_CODE, SCALING_ALLOWED_FEE_CENTS),
    (SRP_CODE, SRP_ALLOWED_FEE_CENTS),
    (PERIO_MAINTENANCE_CODE, PERIO_MAINTENANCE_ALLOWED_FEE_CENTS),
];
const PAST_PERIO_WEEKS_AGO: u64 = 3;
const HISTORY_YEAR: i32 = 2026;
const HISTORY_MONTH: u32 = 1;
const HISTORY_DAY: u32 = 8;
const USUAL_HYGIENE_PATIENT: usize = 18;
const USUAL_HYGIENE_DAYS: [(u32, u32, Hygienist); 5] = [
    (1, 5, Hygienist::First),
    (1, 6, Hygienist::First),
    (1, 7, Hygienist::First),
    (1, 9, Hygienist::First),
    (1, 12, Hygienist::Second),
];

pub fn seed_demo_today(db: &Db, open: &[Weekday]) -> Result<NaiveDate, DemoError> {
    let today = local_time::today_in_zone(db, TIMEZONE).map_err(LocalTimeError::from)?;
    seed_demo(db, today, open)?;
    Ok(today)
}

pub fn seed_demo(db: &Db, today: NaiveDate, open: &[Weekday]) -> Result<(), DemoError> {
    let first_open = first_open_on_or_after(today, open);
    let second_open = first_open_on_or_after(next_day(first_open), open);
    db.in_transaction(|db| {
        require_empty(db)?;
        insert_practice(db)?;
        insert_staff_and_rooms(db)?;
        link_clinician(db)?;
        link_hygienists(db)?;
        insert_schedule_rules(db, open)?;
        insert_appointment_types_and_zones(db, open)?;
        insert_chart_codes(db, today.year() + 1)?;
        configure_booking_catalog(db)?;
        insert_carriers_and_plans(db)?;
        insert_labs(db)?;
        insert_referral_sources(db)?;
        insert_referral_providers(db)?;
        let patient_ids = create_patients(db, today)?;
        seed_person_fields(db, &patient_ids)?;
        show_retained_primary_teeth(db)?;
        book_day(db, first_open, "today", &TODAY, &patient_ids)?;
        book_day(db, second_open, "tomorrow", &TOMORROW, &patient_ids)?;
        book_history(db, today, &patient_ids)?;
        book_reactivation(db, today, open, &patient_ids)?;
        book_usual_hygiene(db, &patient_ids)?;
        book_hygiene_reappointment_sample(db, today, open, &patient_ids)?;
        insert_blockout(db, first_open)?;
        seed_today_flow(db, first_open)?;
        insert_standard_fees(db)?;
        seed_membership_plan(db)?;
        seed_hygiene_last_month_production(db, today, open, &patient_ids)?;
        seed_recall_history(db, today, &patient_ids)?;
        seed_reactivation_treatment(db, today, &patient_ids[REACTIVATION_PATIENT])?;
        seed_past_perio_exam(db, today, &patient_ids[PAST_PERIO_PATIENT])?;
        seed_deposited_payment_from_yesterday(db, today, &patient_ids[YESTERDAY_PAYER_PATIENT])?;
        seed_paid_by_patient_then_carrier(db, today, &patient_ids[MONEY_PATIENT])?;
        seed_billing_identifiers(db)?;
        seed_claims_patient(db, today, &patient_ids[CLAIMS_PATIENT])?;
        seed_composite_plan(db)?;
        seed_ppo_50_plan(db)?;
        seed_ppo_80_max_plan(db)?;
        seed_medicaid_plan(db)?;
        seed_dhmo_plan(db)?;
        seed_crown_frequency_limit(db)?;
        seed_srp_attachment_rules(db)?;
        seed_composite_coverage(db, today, &patient_ids[COMPOSITE_PATIENT])?;
        seed_day_end(db, today, &patient_ids[DAY_END_PATIENT])?;
        seed_scrub_patient(db, today, &patient_ids[SCRUB_PATIENT])?;
        seed_acknowledged_claim(db, today, &patient_ids[ACKNOWLEDGED_CLAIM_PATIENT])?;
        seed_good_faith_visit(db, today, open, &patient_ids[GOOD_FAITH_PATIENT])?;
        seed_predeterminations(db, today, &patient_ids)?;
        seed_full_picture(db, today, &patient_ids[0])?;
        seed_lab_worklist_cases(db, today, &patient_ids)?;
        seed_historical_prescription(db, today, &patient_ids[2])?;
        seed_migrated_patient_and_consent(db, today, &patient_ids[MIGRATED_PATIENT])?;
        seed_integrations(db, today)?;
        Ok(())
    })
}

fn seed_migrated_patient_and_consent(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let historical_year = today.year() - 12;
    let historical_date = NaiveDate::from_ymd_opt(historical_year, 5, 12).unwrap_or(today);
    let edition_text = format!("{historical_year:04}");
    let effective_from = format!("{historical_year:04}-01-01");
    db.conn().execute(
        "INSERT OR IGNORE INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, ?2, ?3, ?4, 0)",
        params![
            COMPOSITE_CODE,
            historical_year,
            effective_from,
            COMPOSITE_DESCRIPTION
        ],
    )?;
    let import_access = Access {
        permission: Permission::ImportRun,
        office_id: None,
    };
    let procedure_id = new_ulid(db)?;
    #[derive(serde::Serialize)]
    struct HistoricalProcedurePayload<'a> {
        procedure_code_id: &'a str,
        code_edition: &'a str,
        service_date: String,
        provider_id: &'a str,
        office_id: &'a str,
        fee_cents: Option<i64>,
        material: &'a str,
        alloy: Option<&'a str>,
        plan_item_id: Option<&'a str>,
        target: AnatomicalTargetInput<'a>,
    }
    let payload = crate::db::to_json(&HistoricalProcedurePayload {
        procedure_code_id: COMPOSITE_CODE,
        code_edition: &edition_text,
        service_date: date_text(historical_date),
        provider_id: DENTIST_ID,
        office_id: DEMO_OFFICE_ID,
        fee_cents: None,
        material: "composite",
        alloy: None,
        plan_item_id: None,
        target: AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: Some("19"),
            surfaces: Some("MO"),
            region_kind: None,
            region: None,
        },
    })?;
    let proc_req = CommandRequest {
        user_id: OWNER_USER_ID,
        idempotency_key: "demo-migrated-historical-procedure",
        request_hash: "demo-migrated-historical-procedure",
    };
    commands::run_refusable(
        db,
        "import_bundle_procedures",
        &proc_req,
        import_access,
        Some(patient_id),
        |db, command| -> Result<String, CommandError> {
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::Procedure,
                    stream_id: &procedure_id,
                    event_type: "completed",
                    schema_version: 1,
                    payload: &payload,
                },
            )?;
            db.conn().execute(
                "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                 VALUES ('legacy_pms', 'procedure', 'LEG-PROC-2014-001', ?1)",
                params![procedure_id],
            )?;
            commands::audit_success(
                db,
                &proc_req,
                "import_bundle_procedures",
                "procedure",
                &procedure_id,
                Some(patient_id),
                command,
            )?;
            Ok(procedure_id.clone())
        },
    )?;
    let claim_req = CommandRequest {
        user_id: OWNER_USER_ID,
        idempotency_key: "demo-migrated-historical-claim",
        request_hash: "demo-migrated-historical-claim",
    };
    imports::import_historical_claim(
        db,
        &claim_req,
        &HistoricalClaim {
            chart_id: &chart_id,
            source_system: "legacy_pms",
            source_claim_id: "LEG-CLM-2014-001",
            carrier_name: "MetLife Dental",
            service_date: historical_date,
            submitted_on: historical_date.succ_opt(),
            status: "received",
            billed_cents: 24_000,
            paid_cents: 19_200,
            patient_cents: 4_800,
            note: Some("Historical claim migrated from legacy PMS"),
        },
    )?;
    let form_req = CommandRequest {
        user_id: DEMO_USER_ID,
        idempotency_key: "demo-migrated-hipaa-consent",
        request_hash: "demo-migrated-hipaa-consent",
    };
    forms::record_hipaa_refusal(
        db,
        &form_req,
        &HipaaRefusal {
            patient_id,
            reason: HipaaRefusalReason::PatientRefused,
            note: Some("Acknowledged verbally at intake"),
            signed_on: historical_date,
            filed_from: "127.0.0.1",
        },
    )?;
    Ok(())
}

fn seed_integrations(db: &Db, today: NaiveDate) -> Result<(), DemoError> {
    let two_hours_ago = (seed_moment(today) - Duration::hours(2)).naive_utc();
    let one_hour_ago = (seed_moment(today) - Duration::hours(1)).naive_utc();
    let two_days_ago_day = today.checked_sub_days(Days::new(2)).unwrap_or(today);
    let yesterday = today.checked_sub_days(Days::new(1)).unwrap_or(today);
    integrations::register_integration(
        db,
        DEMO_PRACTICE_ID,
        "Imaging bridge",
        IntegrationKind::Imaging,
        "Office manager",
        Some(two_hours_ago),
    )
    .map_err(CommandError::from)?;
    integrations::register_integration(
        db,
        DEMO_PRACTICE_ID,
        "Clearinghouse",
        IntegrationKind::Clearinghouse,
        "Office manager",
        Some(one_hour_ago),
    )
    .map_err(CommandError::from)?;
    let analytics_id = integrations::register_integration(
        db,
        DEMO_PRACTICE_ID,
        "Analytics nightly feed",
        IntegrationKind::Analytics,
        "Owner",
        Some(seed_moment(two_days_ago_day).naive_utc()),
    )
    .map_err(CommandError::from)?;
    let failed_day = date_text(yesterday);
    db.at_instant(seed_moment(yesterday), |db| {
        integrations::record_sync_failure(
            db,
            &analytics_id,
            "Nightly analytics endpoint timed out after 30s",
            &[
                ("appointment", "demo-appointment-today-0"),
                ("production_day", &failed_day),
            ],
        )
        .map_err(CommandError::from)?;
        Ok::<(), DemoError>(())
    })?;
    Ok(())
}

fn seed_historical_prescription(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let written_on = today.checked_sub_months(Months::new(14)).unwrap_or(today);
    db.at_instant(seed_moment(written_on), |db| {
        prescriptions::write_prescription(
            db,
            &clinician_request("demo-historical-controlled-prescription"),
            &NewPrescription {
                chart_id: &chart_id,
                prescriber_provider_id: Some(DENTIST_ID),
                office_id: Some(DEMO_OFFICE_ID),
                drug_name: "Hydrocodone/Acetaminophen",
                strength: "5-325 mg",
                directions: "Take 1 tablet by mouth every 6 hours as needed for severe pain",
                quantity: "12 tablets",
                refills: 0,
                dea_schedule: None,
                pregnancy_category: None,
                allergy_override_reason: None,
                pregnancy_warning_acknowledged: false,
            },
        )
    })?;
    Ok(())
}

fn seed_past_perio_exam(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let exam_on = today
        .checked_sub_days(Days::new(7 * PAST_PERIO_WEEKS_AGO))
        .unwrap_or(today);
    let buccal = [
        PerioSite::DistoBuccal,
        PerioSite::Buccal,
        PerioSite::MesioBuccal,
    ];
    let mid_buccal = [PerioSite::Buccal];
    let distal_buccal = [PerioSite::DistoBuccal];
    let mesial_buccal = [PerioSite::MesioBuccal];
    perio::record_perio_readings(
        db,
        &clinician_request("demo-past-perio"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on,
            entries: &[
                PerioEntry {
                    teeth: ToothRange { first: 2, last: 4 },
                    sites: &buccal,
                    depth_mm: Some(3),
                    bleeding: None,
                    suppuration: None,
                    recession_mm: None,
                    fill_empty_only: false,
                    under_threshold: false,
                    mobility: None,
                    furcation: None,
                    mgj_mm: None,
                    mucogingival_defect: None,
                    plaque: None,
                    calculus: None,
                },
                PerioEntry {
                    teeth: ToothRange { first: 3, last: 3 },
                    sites: &mid_buccal,
                    depth_mm: Some(5),
                    bleeding: Some(true),
                    suppuration: Some(true),
                    recession_mm: Some(2),
                    fill_empty_only: false,
                    under_threshold: false,
                    mobility: None,
                    furcation: None,
                    mgj_mm: None,
                    mucogingival_defect: None,
                    plaque: None,
                    calculus: None,
                },
                PerioEntry {
                    teeth: ToothRange { first: 2, last: 2 },
                    sites: &distal_buccal,
                    depth_mm: None,
                    bleeding: None,
                    suppuration: None,
                    recession_mm: Some(1),
                    fill_empty_only: false,
                    under_threshold: false,
                    mobility: None,
                    furcation: None,
                    mgj_mm: None,
                    mucogingival_defect: None,
                    plaque: None,
                    calculus: None,
                },
                PerioEntry {
                    teeth: ToothRange { first: 4, last: 4 },
                    sites: &mesial_buccal,
                    depth_mm: None,
                    bleeding: None,
                    suppuration: None,
                    recession_mm: Some(-1),
                    fill_empty_only: false,
                    under_threshold: false,
                    mobility: None,
                    furcation: None,
                    mgj_mm: None,
                    mucogingival_defect: None,
                    plaque: None,
                    calculus: None,
                },
            ],
        },
    )?;
    Ok(())
}

fn first_open_on_or_after(from: NaiveDate, open: &[Weekday]) -> NaiveDate {
    (0..DAYS_IN_WEEK)
        .filter_map(|offset| from.checked_add_days(Days::new(offset)))
        .find(|day| open.contains(&day.weekday()))
        .unwrap_or(from)
}

fn next_day(today: NaiveDate) -> NaiveDate {
    today.succ_opt().unwrap_or(today)
}

fn previous_day(today: NaiveDate) -> NaiveDate {
    today.pred_opt().unwrap_or(today)
}

fn require_empty(db: &Db) -> Result<(), DemoError> {
    let has_practice: bool =
        db.conn()
            .query_row("SELECT EXISTS (SELECT 1 FROM practice)", [], |row| {
                row.get(0)
            })?;
    if has_practice {
        Err(DemoError::AlreadySeeded)
    } else {
        Ok(())
    }
}

fn insert_practice(db: &Db) -> rusqlite::Result<()> {
    let conn = db.conn();
    conn.execute(
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Riverbend Family Dental', ?2)",
        [DEMO_PRACTICE_ID, TIMEZONE],
    )?;
    organization::insert_chart_of_accounts(db, DEMO_PRACTICE_ID)?;
    conn.execute(
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '410 Riverbend Avenue', 'Chicago', 'IL', '60614', ?2)",
        [DEMO_BUILDING_ID, TIMEZONE],
    )?;
    conn.execute(
        "INSERT INTO office (id, practice_id, building_id, name, daily_production_goal_cents) \
         VALUES (?1, ?2, ?3, 'Riverbend', 950000)",
        [DEMO_OFFICE_ID, DEMO_PRACTICE_ID, DEMO_BUILDING_ID],
    )?;
    conn.execute(
        "INSERT INTO user (id, name, login) VALUES (?1, 'Front Desk', ?2)",
        [DEMO_USER_ID, DEMO_USER_LOGIN],
    )?;
    assign_template(db, DEMO_USER_ID, FRONT_DESK_TEMPLATE)?;
    conn.execute(
        "INSERT INTO user (id, name) VALUES (?1, 'Dr. Naomi Abernathy')",
        [CLINICIAN_USER_ID],
    )?;
    assign_template(db, CLINICIAN_USER_ID, DENTIST_TEMPLATE)?;
    conn.execute(
        "INSERT INTO user_override \
         (id, position, user_id, permission, effect, reason, permanent_reason, granted_by) \
         VALUES (?1, 1, ?2, ?3, 'grant', ?4, ?5, ?6)",
        [
            &new_ulid(db)?,
            DEMO_USER_ID,
            CHART_VIEW_PERMISSION,
            CHART_VIEW_REASON,
            CHART_VIEW_REASON,
            CLINICIAN_USER_ID,
        ],
    )?;
    conn.execute(
        "INSERT INTO user_override \
         (id, position, user_id, permission, effect, reason, permanent_reason, granted_by) \
         VALUES (?1, 2, ?2, ?3, 'grant', ?4, ?5, ?6)",
        [
            &new_ulid(db)?,
            DEMO_USER_ID,
            CHART_RECORD_PERMISSION,
            CHART_RECORD_REASON,
            CHART_RECORD_REASON,
            CLINICIAN_USER_ID,
        ],
    )?;
    conn.execute(
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, ?3, ?3, ?3, '', ?4)",
        params![
            SEED_COMMAND_ID,
            DEMO_USER_ID,
            SEED_OPERATION,
            SqlInstant(db.now_utc())
        ],
    )?;
    insert_templated_user(db, OWNER_USER_ID, "Owner", OWNER_TEMPLATE)?;
    insert_templated_user(db, DEMO_BILLING_USER_ID, "Billing", BILLING_TEMPLATE)?;
    insert_templated_user(db, DEMO_MANAGER_USER_ID, "Office Manager", MANAGER_TEMPLATE)?;
    insert_templated_user(
        db,
        DEMO_STOCK_FRONT_DESK_USER_ID,
        "Stock Front Desk",
        FRONT_DESK_TEMPLATE,
    )?;
    for row in DEMO_ROLE_USERS.iter().filter(|row| row.is_new_user()) {
        insert_templated_user(db, row.user_id, row.user_name, row.template)?;
    }
    Ok(())
}

fn insert_staff_and_rooms(db: &Db) -> rusqlite::Result<()> {
    let providers = std::iter::once((DENTIST_ID, "Dr. Naomi Abernathy", "dentist")).chain(
        HYGIENISTS
            .iter()
            .map(|hygienist| (hygienist.id(), hygienist.name(), "hygienist")),
    );
    for (id, name, role) in providers {
        db.conn().execute(
            "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, ?3, ?4)",
            [id, DEMO_PRACTICE_ID, name, role],
        )?;
        db.conn().execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, ?3)",
            [id, DEMO_OFFICE_ID, EFFECTIVE_FROM],
        )?;
    }
    for chair in CHAIRS {
        db.conn().execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, ?3)",
            [chair.id(), DEMO_OFFICE_ID, chair.name()],
        )?;
    }
    Ok(())
}

fn link_hygienists(db: &Db) -> Result<(), DemoError> {
    for (user_id, hygienist, key) in [
        (HYGIENIST_USER_ID, Hygienist::First, "demo-link-hygienist"),
        (
            EXPANDED_FUNCTION_USER_ID,
            Hygienist::Second,
            "demo-link-expanded-function",
        ),
    ] {
        organization::set_provider_user(
            db,
            &CommandRequest {
                user_id: OWNER_USER_ID,
                idempotency_key: key,
                request_hash: BOOKED_BY_REQUEST_HASH,
            },
            hygienist.id(),
            Some(user_id),
        )?;
    }
    Ok(())
}

fn link_clinician(db: &Db) -> Result<(), DemoError> {
    organization::set_provider_user(
        db,
        &CommandRequest {
            user_id: OWNER_USER_ID,
            idempotency_key: "demo-link-clinician",
            request_hash: BOOKED_BY_REQUEST_HASH,
        },
        DENTIST_ID,
        Some(CLINICIAN_USER_ID),
    )?;
    Ok(())
}

fn insert_schedule_rules(db: &Db, open: &[Weekday]) -> rusqlite::Result<()> {
    for weekday in open.iter().map(Weekday::num_days_from_sunday) {
        for (from, to) in [(OPENS, LUNCH_STARTS), (LUNCH_ENDS, CLOSES)] {
            db.conn().execute(
                "INSERT INTO availability_rule \
                 (office_id, weekday, start_time, end_time, effective_from) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![DEMO_OFFICE_ID, weekday, from, to, EFFECTIVE_FROM],
            )?;
        }
    }
    Ok(())
}

fn insert_appointment_types_and_zones(db: &Db, open: &[Weekday]) -> rusqlite::Result<()> {
    for kind in KINDS {
        db.conn().execute(
            "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                kind.id(),
                DEMO_PRACTICE_ID,
                kind.name(),
                kind.tint(),
                matches!(kind, Kind::Emergency)
            ],
        )?;
    }
    db.conn().execute(
        "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) \
         VALUES (?1, ?2)",
        params![Kind::SurgicalExtraction.id(), SURGERY_CHAIR.id()],
    )?;
    for (chair, kind, from, to) in [
        (Chair::One, Kind::CrownEndo, OPENS, LUNCH_STARTS),
        (Chair::Four, Kind::Hygiene, OPENS, LUNCH_STARTS),
        (
            Chair::Three,
            Kind::Emergency,
            EMERGENCY_ZONE_STARTS,
            EMERGENCY_ZONE_ENDS,
        ),
    ] {
        for weekday in open.iter().map(Weekday::num_days_from_sunday) {
            db.conn().execute(
                "INSERT INTO schedule_zone \
                 (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, effective_from) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    DEMO_OFFICE_ID,
                    chair.id(),
                    kind.id(),
                    weekday,
                    from,
                    to,
                    EFFECTIVE_FROM
                ],
            )?;
        }
    }
    Ok(())
}

fn insert_carriers_and_plans(db: &Db) -> rusqlite::Result<()> {
    for carrier in CARRIERS {
        let carrier_id = new_ulid(db)?;
        db.conn().execute(
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            params![carrier_id, DEMO_PRACTICE_ID, carrier],
        )?;
        for plan in PLAN_NAMES {
            db.conn().execute(
                "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![new_ulid(db)?, DEMO_PRACTICE_ID, carrier_id, plan],
            )?;
        }
    }
    Ok(())
}

fn insert_labs(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO lab (id, practice_id, name, phone, turnaround_business_days) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            LAB_CASE_LAB,
            LAB_CASE_PHONE,
            LAB_CASE_TURNAROUND_DAYS
        ],
    )?;
    Ok(())
}

fn insert_referral_sources(db: &Db) -> rusqlite::Result<()> {
    for (position, name) in (1_i64..).zip(REFERRAL_SOURCES) {
        db.conn().execute(
            "INSERT INTO referral_source (id, practice_id, name, position) \
             VALUES (?1, ?2, ?3, ?4)",
            params![new_ulid(db)?, DEMO_PRACTICE_ID, name, position],
        )?;
    }
    Ok(())
}

fn insert_referral_providers(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO referral_provider \
         (id, practice_id, name, specialty, practice_name, phone, email, direction) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'outgoing')",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            "Dr. Nadia Okafor",
            "Endodontics",
            "Front Range Endodontics",
            "303-555-0191",
            "referrals@frontrangeendo.example",
        ],
    )?;
    let source_id = new_ulid(db)?;
    let position = REFERRAL_SOURCES.len() as i64 + 1;
    db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            &source_id,
            DEMO_PRACTICE_ID,
            "Dr. Samuel Reyes (General Dentistry)",
            position,
        ],
    )?;
    db.conn().execute(
        "INSERT INTO referral_provider \
         (id, practice_id, name, specialty, practice_name, phone, email, direction, referral_source_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'incoming', ?8)",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            "Dr. Samuel Reyes",
            "General Dentistry",
            "LoDo Family Dental",
            "303-555-0192",
            "dr.reyes@lodofamily.example",
            &source_id,
        ],
    )?;
    Ok(())
}

fn configure_booking_catalog(db: &Db) -> Result<(), DemoError> {
    set_booking(
        db,
        "demo-type-hygiene",
        Kind::Hygiene,
        Some(ProviderRole::Hygienist),
        Some(60),
        Some(15),
    )?;
    set_booking(
        db,
        "demo-type-crown",
        Kind::CrownEndo,
        Some(ProviderRole::Dentist),
        Some(75),
        None,
    )?;
    set_booking(
        db,
        "demo-type-restorative",
        Kind::Restorative,
        None,
        Some(60),
        None,
    )?;
    set_booking(
        db,
        "demo-type-emergency",
        Kind::Emergency,
        None,
        Some(30),
        None,
    )?;
    set_booking(
        db,
        "demo-type-new-patient",
        Kind::NewPatient,
        Some(ProviderRole::Dentist),
        Some(60),
        None,
    )?;
    set_booking(
        db,
        "demo-type-surgical-extraction",
        Kind::SurgicalExtraction,
        Some(ProviderRole::Dentist),
        Some(60),
        None,
    )?;
    organization::set_appointment_type_procedure_code(
        db,
        &CommandRequest {
            user_id: OWNER_USER_ID,
            idempotency_key: "demo-type-new-patient-code",
            request_hash: BOOKED_BY_REQUEST_HASH,
        },
        Kind::NewPatient.id(),
        Some(NEW_PATIENT_EXAM_CODE),
    )?;
    Ok(())
}

fn set_booking(
    db: &Db,
    key: &str,
    kind: Kind,
    role: Option<ProviderRole>,
    default_minutes: Option<i64>,
    exam_minutes: Option<i64>,
) -> Result<(), DemoError> {
    organization::set_appointment_type_booking(
        db,
        &CommandRequest {
            user_id: OWNER_USER_ID,
            idempotency_key: key,
            request_hash: BOOKED_BY_REQUEST_HASH,
        },
        kind.id(),
        role,
        default_minutes,
        exam_minutes,
    )?;
    Ok(())
}

fn history_date(today: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(HISTORY_YEAR, HISTORY_MONTH, HISTORY_DAY).unwrap_or(today)
}

fn reactivation_on(today: NaiveDate, open: &[Weekday]) -> NaiveDate {
    let anchor = (0..=REACTIVATION_WALK_DAYS)
        .filter_map(|offset| today.checked_sub_days(Days::new(offset)))
        .find_map(|day| day.checked_sub_months(Months::new(REACTIVATION_MONTHS_AGO)))
        .unwrap_or(today);
    (0..=REACTIVATION_WALK_DAYS)
        .filter_map(|offset| anchor.checked_sub_days(Days::new(offset)))
        .find(|day| open.contains(&day.weekday()))
        .unwrap_or(anchor)
}

fn book_reactivation(
    db: &Db,
    today: NaiveDate,
    open: &[Weekday],
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let visit = hygiene(
        REACTIVATION_PATIENT,
        Chair::Three,
        Hygienist::Third,
        ("08:00", "09:00"),
        ("08:45", "09:00"),
        Outcome::Completed,
    );
    book_visit(
        db,
        "demo-appointment-reactivation",
        reactivation_on(today, open),
        &visit,
        &patient_ids[REACTIVATION_PATIENT],
        false,
    )
}

fn reactivation_service_on(today: NaiveDate) -> NaiveDate {
    let months_ago = RECALL_HISTORY
        .iter()
        .find(|(patient, _)| *patient == REACTIVATION_PATIENT)
        .map(|(_, months)| *months)
        .unwrap_or(RECALL_INTERVAL_MONTHS);
    let prophy_on = today
        .checked_sub_months(Months::new(months_ago))
        .unwrap_or(today)
        .max(first_code_day());
    prophy_on
        .checked_add_days(Days::new(1))
        .unwrap_or(prophy_on)
}

fn seed_reactivation_treatment(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let completed = clinical::complete_procedure(
        db,
        &clinician_request("demo-reactivation-crown"),
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: reactivation_service_on(today),
            provider_id: DENTIST_ID,
            office_id: DEMO_OFFICE_ID,
            target: tooth(REACTIVATION_TOOTH, None),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )?;
    charges::post_charge(
        db,
        &billing_request("demo-reactivation-charge"),
        &completed.procedure_id,
    )?;
    db.at_instant(seed_moment(previous_day(today)), |db| {
        plans::save_plan_version(
            db,
            &clinician_request("demo-reactivation-plan"),
            &PlanVersion {
                plan: PlanTarget::NewPlan {
                    chart_id: &chart_id,
                },
                label: REACTIVATION_PLAN_LABEL,
                items: &[PlannedItem {
                    procedure_code_id: BUILDUP_CODE,
                    phase: CURRENT_PHASE,
                    target: Some(tooth(REACTIVATION_PLAN_TOOTH, None)),
                    material: None,
                    alloy: None,
                }],
            },
        )?;
        let item_id = chart_events::plan::current_plan_item_id_for_tooth(
            db,
            &chart_id,
            REACTIVATION_PLAN_TOOTH,
        )?;
        plans::accept_plan_item(
            db,
            &clinician_request("demo-reactivation-accept"),
            &item_id,
            &ExpectedFigures::default(),
        )?;
        Ok::<(), DemoError>(())
    })?;
    seed_reactivation_radiograph(db, today, patient_id, &chart_id)?;
    Ok(())
}

fn reactivation_radiograph_on(today: NaiveDate) -> NaiveDate {
    today
        .checked_sub_months(Months::new(REACTIVATION_RADIOGRAPH_MONTHS_AGO))
        .unwrap_or(today)
}

fn seed_reactivation_radiograph(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
    chart_id: &str,
) -> Result<(), DemoError> {
    let acquired_on = reactivation_radiograph_on(today);
    let relative_path = format!("{chart_id}/{REACTIVATION_RADIOGRAPH_FILE}");
    let request = clinician_request("demo-reactivation-radiograph");
    commands::run_for_patient(
        db,
        documents::REGISTER_DOCUMENT,
        &request,
        Access {
            permission: Permission::ChartRecord,
            office_id: None,
        },
        Some(patient_id),
        |db, command_id| {
            let document_id = new_ulid(db)?;
            #[derive(serde::Serialize)]
            struct DemoDocumentPayload<'a> {
                relative_path: &'a str,
                checksum: String,
                kind: &'a str,
                media_type: &'a str,
                teeth: [&'a str; 0],
                procedure_id: Option<&'a str>,
                provider_id: Option<&'a str>,
                acquired_on: String,
            }
            let payload = crate::db::to_json(&DemoDocumentPayload {
                relative_path: &relative_path,
                checksum: sha256_hex(DEMO_RADIOGRAPH_BYTES),
                kind: DocumentKind::Radiograph.as_str(),
                media_type: REACTIVATION_RADIOGRAPH_MEDIA_TYPE,
                teeth: [],
                procedure_id: None,
                provider_id: None,
                acquired_on: date_text(acquired_on),
            })?;
            chart_events::append_event(
                db,
                command_id,
                db.now_utc(),
                &NewEvent {
                    chart_id,
                    stream_type: StreamType::Document,
                    stream_id: &document_id,
                    event_type: documents::REGISTERED_EVENT,
                    schema_version: 1,
                    payload: &payload,
                },
            )?;
            commands::audit_success(
                db,
                &request,
                documents::REGISTER_DOCUMENT,
                "document",
                &document_id,
                Some(patient_id),
                command_id,
            )?;
            Ok(document_id)
        },
    )?;
    Ok(())
}

fn last_month(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
    let from = start.checked_sub_months(Months::new(1)).unwrap_or(start);
    (from, start.checked_sub_days(Days::new(1)).unwrap_or(from))
}

fn hygiene_rate_days(today: NaiveDate, open: &[Weekday]) -> Vec<NaiveDate> {
    let (from, to) = last_month(today);
    let history = history_date(today);
    let mut days = Vec::new();
    let mut cursor = from;
    loop {
        if cursor != history && open.contains(&cursor.weekday()) {
            days.push(cursor);
        }
        if cursor >= to {
            break;
        }
        let Some(next) = cursor.succ_opt() else {
            break;
        };
        cursor = next;
    }
    days
}

fn rate_day(days: &[NaiveDate], index: usize) -> Result<NaiveDate, DemoError> {
    days.get(index)
        .copied()
        .ok_or(DemoError::Database(rusqlite::Error::QueryReturnedNoRows))
}

fn rate_hygiene(patient: usize, hygienist: Hygienist, outcome: Outcome) -> Visit {
    hygiene(
        patient,
        Chair::Four,
        hygienist,
        ("08:30", "09:30"),
        ("09:15", "09:25"),
        outcome,
    )
}

fn book_rate_visit(
    db: &Db,
    patient: usize,
    hygienist: Hygienist,
    visit_on: NaiveDate,
    next: Option<(Hygienist, NaiveDate)>,
    offset: usize,
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let visit_key = format!("demo-appointment-hygiene-rate-{offset}-visit");
    let next_key = format!("demo-appointment-hygiene-rate-{offset}-next");
    db.at_instant(seed_moment(visit_on), |db| {
        book_visit(
            db,
            &visit_key,
            visit_on,
            &rate_hygiene(patient, hygienist, Outcome::Completed),
            &patient_ids[patient],
            false,
        )?;
        if let Some((later, on)) = next {
            book_visit(
                db,
                &next_key,
                on,
                &rate_hygiene(patient, later, Outcome::Confirmed),
                &patient_ids[patient],
                false,
            )?;
        }
        Ok(())
    })
}

fn book_hygiene_reappointment_sample(
    db: &Db,
    today: NaiveDate,
    open: &[Weekday],
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let days = hygiene_rate_days(today, open);
    let mut slot = 0;
    for (offset, (patient, hygienist, next_hygienist)) in
        HYGIENE_RATE_SAMPLES.into_iter().enumerate()
    {
        let visit_on = rate_day(&days, slot)?;
        slot += 1;
        let next = match next_hygienist {
            Some(later) => {
                let on = rate_day(&days, slot)?;
                slot += 1;
                Some((later, on))
            }
            None => None,
        };
        book_rate_visit(db, patient, hygienist, visit_on, next, offset, patient_ids)?;
    }
    let cancel_on = rate_day(&days, slot)?;
    let cancel_book_key = "demo-appointment-hygiene-rate-cancelled-book";
    db.at_instant(seed_moment(cancel_on), |db| {
        book_visit(
            db,
            cancel_book_key,
            cancel_on,
            &rate_hygiene(SOREN_VALE, Hygienist::First, Outcome::Booked),
            &patient_ids[SOREN_VALE],
            false,
        )?;
        let appointment_id = booked_id(db, cancel_book_key)?;
        schedule::cancel_appointment(
            db,
            &request("demo-appointment-hygiene-rate-cancelled"),
            &appointment_id,
        )?;
        Ok(())
    })
}

fn seed_hygiene_last_month_production(
    db: &Db,
    today: NaiveDate,
    open: &[Weekday],
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let on = rate_day(&hygiene_rate_days(today, open), 0)?;
    let soren_chart = office_chart_id(db, &patient_ids[SOREN_VALE])?;
    let gideon_chart = office_chart_id(db, &patient_ids[GIDEON_HARROW])?;
    db.at_instant(seed_moment(on), |db| {
        for (key, chart_id, code_id, provider_id) in [
            (
                "demo-hygiene-last-month-prophy",
                soren_chart.as_str(),
                PROPHY_CODE,
                Hygienist::First.id(),
            ),
            (
                "demo-hygiene-last-month-dentist",
                gideon_chart.as_str(),
                MOUTH_CODE,
                DENTIST_ID,
            ),
        ] {
            let completed = clinical::complete_procedure(
                db,
                &clinician_request(key),
                &CompletedProcedure {
                    chart_id,
                    procedure_code_id: code_id,
                    service_date: on,
                    provider_id,
                    office_id: DEMO_OFFICE_ID,
                    target: region("whole_mouth", None),
                    plan_item_id: None,
                    material: None,
                    alloy: None,
                    missing_tooth_override: None,
                    appointment_id: None,
                },
            )?;
            charges::post_charge(
                db,
                &billing_request(&format!("{key}-charge")),
                &completed.procedure_id,
            )?;
        }
        Ok(())
    })
}

fn book_history(db: &Db, today: NaiveDate, patient_ids: &[String]) -> Result<(), DemoError> {
    let visit = Visit {
        patient: HISTORY_PATIENT,
        chair: Chair::Four,
        kind: Kind::Hygiene,
        visit: ("08:00", "09:00"),
        dentist: None,
        hygienist: Some(Hygienist::First),
        outcome: Outcome::Booked,
        asap: false,
    };
    book_visit(
        db,
        "demo-appointment-history",
        history_date(today),
        &visit,
        &patient_ids[HISTORY_PATIENT],
        false,
    )
}

fn book_usual_hygiene(db: &Db, patient_ids: &[String]) -> Result<(), DemoError> {
    for (index, (month, day, hygienist)) in USUAL_HYGIENE_DAYS.iter().enumerate() {
        let visit = Visit {
            patient: USUAL_HYGIENE_PATIENT,
            chair: Chair::Four,
            kind: Kind::Hygiene,
            visit: ("08:00", "09:00"),
            dentist: None,
            hygienist: Some(*hygienist),
            outcome: Outcome::Booked,
            asap: false,
        };
        let on = NaiveDate::from_ymd_opt(HISTORY_YEAR, *month, *day).unwrap_or(NaiveDate::MIN);
        book_visit(
            db,
            &format!("demo-appointment-usual-{index}"),
            on,
            &visit,
            &patient_ids[USUAL_HYGIENE_PATIENT],
            false,
        )?;
    }
    Ok(())
}

fn recorded_birth_date(day: NaiveDate, first_name: &str, last_name: &str) -> Option<NaiveDate> {
    let years = match (first_name, last_name) {
        NINE_YEAR_OLD => NINE_YEARS,
        FULL_PICTURE_PATIENT_NAME => ADULT_YEARS,
        TEEN_WITH_PRIMARY_TEETH => TEEN_YEARS,
        GOOD_FAITH_PATIENT_NAME => GOOD_FAITH_PATIENT_YEARS,
        _ => return None,
    };
    let year = day.year() - years;
    Some(
        day.with_year(year)
            .unwrap_or_else(|| NaiveDate::from_ymd_opt(year, 2, 28).unwrap_or(day)),
    )
}

fn show_retained_primary_teeth(db: &Db) -> Result<(), DemoError> {
    let patient_id: String = db.conn().query_row(
        "SELECT target_id FROM external_identifier \
         WHERE source = ?1 AND entity_type = ?2 AND raw_value = ?3",
        params![CHART_NUMBER_SOURCE, CHART_NUMBER_ENTITY, TEEN_CHART_NUMBER],
        |row| row.get(0),
    )?;
    let chart_id = office_chart_id(db, &patient_id)?;
    chart_state::set_show_primary_teeth(db, &request(SHOW_PRIMARY_TEETH_KEY), &chart_id, true)?;
    Ok(())
}

fn request<'a>(idempotency_key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: DEMO_USER_ID,
        idempotency_key,
        request_hash: BOOKED_BY_REQUEST_HASH,
    }
}

fn seed_person_fields(db: &Db, patient_ids: &[String]) -> Result<(), DemoError> {
    let marisol = &patient_ids[MARISOL_PATIENT];
    patients::set_person_details(
        db,
        &request("demo-person-details-marisol"),
        &PersonDetails {
            patient_id: marisol,
            preferred_name: None,
            sex: Some(Sex::Female),
            language: Some("es"),
            interpreter_needed: false,
        },
    )?;
    patients::set_provider_of_record(
        db,
        &request("demo-provider-of-record-marisol"),
        marisol,
        Some(DENTIST_ID),
    )?;
    patients::set_person_details(
        db,
        &request("demo-person-details-dmitri"),
        &PersonDetails {
            patient_id: &patient_ids[DMITRI_PATIENT],
            preferred_name: Some("Dima"),
            sex: Some(Sex::Male),
            language: Some("ru"),
            interpreter_needed: true,
        },
    )?;
    Ok(())
}

fn create_patients(db: &Db, today: NaiveDate) -> Result<Vec<String>, DemoError> {
    let mut patient_ids = Vec::new();
    for (index, (first_name, last_name, chart_number)) in PATIENTS.iter().enumerate() {
        let key = format!("demo-patient-{index}");
        let person_id = patients::create_person(
            db,
            &request(&format!("{key}-person")),
            &NewPerson {
                first_name,
                last_name,
                birth_date: recorded_birth_date(today, first_name, last_name),
                mobile_phone: (index == LATE_BRIDGE_PATIENT).then_some(LATE_BRIDGE_PHONE),
                email: None,
            },
        )?;
        let patient_id = patients::create_patient(
            db,
            &request(&format!("{key}-patient")),
            &NewPatient {
                person_id: &person_id,
                practice_id: DEMO_PRACTICE_ID,
                home_office_id: DEMO_OFFICE_ID,
            },
        )?;
        patients::set_responsible_party(
            db,
            &request(&format!("{key}-responsible")),
            &NewResponsibleParty {
                patient_id: &patient_id,
                person_id: &person_id,
                effective_from: today,
            },
        )?;
        if let Some(chart_number) = chart_number {
            db.conn().execute(
                "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    CHART_NUMBER_SOURCE,
                    CHART_NUMBER_ENTITY,
                    chart_number,
                    patient_id
                ],
            )?;
        }
        patient_ids.push(patient_id);
    }
    Ok(patient_ids)
}

fn local(on: NaiveDate, time: &str) -> String {
    format!("{on}T{time}:00")
}

fn range<'a>(starts_local: &'a str, ends_local: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn seed_today_flow(db: &Db, on: NaiveDate) -> Result<(), DemoError> {
    let office_today = local_time::local_today(db, DEMO_OFFICE_ID).map_err(LocalTimeError::from)?;
    if on != office_today {
        return Ok(());
    }
    let arrived = booked_id(db, "demo-appointment-today-0")?;
    let seated = booked_id(db, "demo-appointment-today-1")?;
    let checked_out = booked_id(db, "demo-appointment-today-2")?;
    schedule::mark_arrived(db, &request("demo-flow-arrived"), &arrived)?;
    schedule::seat_patient(db, &request("demo-flow-seated"), &seated)?;
    schedule::check_out(db, &request("demo-flow-checked-out"), &checked_out)?;
    if let Some(index) = TODAY
        .iter()
        .position(|visit| matches!(visit.outcome, Outcome::NoShow))
    {
        let missed = booked_id(db, &format!("demo-appointment-today-{index}"))?;
        schedule::mark_no_show(db, &request("demo-flow-no-show"), &missed)?;
    }
    Ok(())
}

fn booked_id(db: &Db, key: &str) -> Result<String, DemoError> {
    db.conn()
        .query_row(
            "SELECT result FROM command WHERE operation = 'book_appointment' AND idempotency_key = ?1",
            [key],
            |row| row.get(0),
        )
        .map_err(DemoError::from)
}

fn book_day(
    db: &Db,
    on: NaiveDate,
    day_key: &str,
    visits: &[Visit],
    patient_ids: &[String],
) -> Result<(), DemoError> {
    for (index, visit) in visits.iter().enumerate() {
        let key = format!("demo-appointment-{day_key}-{index}");
        let hold_no_show = matches!(visit.outcome, Outcome::NoShow);
        book_visit(
            db,
            &key,
            on,
            visit,
            &patient_ids[visit.patient],
            hold_no_show,
        )?;
    }
    Ok(())
}

fn book_visit(
    db: &Db,
    key: &str,
    on: NaiveDate,
    visit: &Visit,
    patient_id: &str,
    hold_no_show: bool,
) -> Result<(), DemoError> {
    let starts = local(on, visit.visit.0);
    let ends = local(on, visit.visit.1);
    let whole_visit = range(&starts, &ends);
    let exam = visit
        .dentist
        .map(|(from, to)| (local(on, from), local(on, to)));
    let booked = schedule::book_appointment(
        db,
        &request(key),
        &NewAppointment {
            patient_id,
            office_id: DEMO_OFFICE_ID,
            visit: whole_visit,
            operatory: Some(ResourceSegment {
                resource_id: visit.chair.id(),
                range: whole_visit,
            }),
            dentist: exam.as_ref().map(|(from, to)| ResourceSegment {
                resource_id: DENTIST_ID,
                range: range(from, to),
            }),
            hygienist: visit.hygienist.map(|hygienist| ResourceSegment {
                resource_id: hygienist.id(),
                range: whole_visit,
            }),
            appointment_type_id: Some(visit.kind.id()),
        },
    )?;
    if visit.asap {
        db.conn().execute(
            "UPDATE appointment SET asap = 1 WHERE id = ?1",
            [&booked.appointment_id],
        )?;
    }
    if !hold_no_show {
        record_outcome(db, &booked.appointment_id, visit.outcome)?;
    }
    Ok(())
}

fn record_outcome(db: &Db, appointment_id: &str, outcome: Outcome) -> Result<(), DemoError> {
    let Some(event_type) = outcome.event_type() else {
        return Ok(());
    };
    schedule::insert_event_at(
        db,
        appointment_id,
        event_type,
        db.now_utc(),
        DEMO_USER_ID,
        SEED_COMMAND_ID,
    )?;
    let state = schedule::rebuild_state(db, appointment_id)?;
    db.conn().execute(
        "UPDATE appointment SET status = ?1, confirmation = ?2, flow = ?3 WHERE id = ?4",
        params![
            state.status.as_str(),
            state.confirmation.as_str(),
            flow_column(state.flow),
            appointment_id
        ],
    )?;
    Ok(())
}

fn insert_blockout(db: &Db, on: NaiveDate) -> Result<(), DemoError> {
    let starts = local(on, BLOCKOUT.0);
    let ends = local(on, BLOCKOUT.1);
    let resolved = local_time::resolve_range(db, DEMO_OFFICE_ID, &range(&starts, &ends))?;
    db.conn().execute(
        "INSERT INTO resource_reservation \
         (office_id, role, operatory_id, starts_at, ends_at, created_command_id) \
         VALUES (?1, 'operatory', ?2, ?3, ?4, ?5)",
        params![
            DEMO_OFFICE_ID,
            BLOCKOUT_CHAIR.id(),
            SqlInstant(resolved.starts_at),
            SqlInstant(resolved.ends_at),
            SEED_COMMAND_ID
        ],
    )?;
    Ok(())
}

fn insert_templated_user(db: &Db, id: &str, name: &str, template: &str) -> rusqlite::Result<()> {
    db.conn()
        .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", [id, name])?;
    assign_template(db, id, template)
}

fn assign_template(db: &Db, user_id: &str, template: &str) -> rusqlite::Result<()> {
    let assigned = db.conn().execute(
        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
         SELECT ?1, ?2, id, ?3 FROM role WHERE template_key = ?4",
        [&new_ulid(db)?, user_id, EFFECTIVE_FROM, template],
    )?;
    if assigned != 1 {
        return Err(rusqlite::Error::StatementChangedRows(assigned));
    }
    Ok(())
}

fn insert_chart_codes(db: &Db, next_edition_year: i32) -> rusqlite::Result<()> {
    for (id, code, effect, area, description) in [
        (
            RETAINER_CODE,
            "DEMO-RET",
            Some("bridge_retainer"),
            None,
            "Bridge retainer",
        ),
        (PONTIC_CODE, "DEMO-PON", Some("pontic"), None, "Pontic"),
        (
            EXTRACTION_CODE,
            "DEMO-EXT",
            Some("extraction"),
            None,
            "Extraction",
        ),
        (QUADRANT_CODE, "DEMO-QUAD", None, None, "Quadrant procedure"),
        (
            MOUTH_CODE,
            "DEMO-MOUTH",
            None,
            None,
            "Whole-mouth procedure",
        ),
        (
            ROOT_CANAL_CODE,
            "DEMO-RCT",
            Some("root_canal"),
            None,
            "Root canal",
        ),
        (
            SCALING_CODE,
            "DEMO-SCAL",
            None,
            Some("quadrant"),
            "Scaling and root planing",
        ),
        (
            PROPHY_CODE,
            "DEMO-PROPHY",
            None,
            Some("mouth"),
            "Prophylaxis",
        ),
        (
            CHILD_PROPHY_CODE,
            CHILD_PROPHY_CDT,
            None,
            Some("mouth"),
            CHILD_PROPHY_DESCRIPTION,
        ),
        (
            SEALANT_CODE,
            SEALANT_CDT,
            Some("sealant"),
            Some("tooth"),
            SEALANT_DESCRIPTION,
        ),
        (CROWN_CODE, "DEMO-CRN", None, Some("tooth"), "Crown"),
        (BUILDUP_CODE, "DEMO-BLD", None, None, "Core buildup"),
        (EXAM_CODE, "DEMO-EXAM", None, None, "Periodic exam"),
        (BITEWINGS_CODE, "DEMO-BWX", None, None, "Bitewings"),
        (FULL_MOUTH_CODE, "DEMO-FMX", None, None, "Full mouth series"),
        (
            COMPOSITE_CODE,
            COMPOSITE_CDT,
            Some("restoration"),
            Some("surface"),
            COMPOSITE_DESCRIPTION,
        ),
        (
            NEW_PATIENT_EXAM_CODE,
            NEW_PATIENT_EXAM_CDT,
            None,
            None,
            NEW_PATIENT_EXAM_DESCRIPTION,
        ),
        (
            MEMBERSHIP_CODE,
            MEMBERSHIP_CDT,
            None,
            Some("none"),
            MEMBERSHIP_DESCRIPTION,
        ),
        (SRP_CODE, SRP_CDT, None, Some("quadrant"), SRP_DESCRIPTION),
        (
            PERIO_MAINTENANCE_CODE,
            PERIO_MAINTENANCE_CDT,
            None,
            Some("mouth"),
            PERIO_MAINTENANCE_DESCRIPTION,
        ),
    ] {
        db.conn().execute(
            "INSERT INTO procedurecode (id, practice_id, code, chart_effect, treatment_area) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, DEMO_PRACTICE_ID, code, effect, area],
        )?;
        db.conn().execute(
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, ?2, printf('%04d-01-01', ?2), ?3)",
            params![id, DEMO_CODE_EDITION_YEAR, description],
        )?;
    }
    db.conn().execute(
        "UPDATE procedurecode SET surface_count = 2 WHERE id = ?1",
        [COMPOSITE_CODE],
    )?;
    for (id, kind) in HISTORY_KINDS {
        db.conn().execute(
            "UPDATE procedurecode SET history_kind = ?2 WHERE id = ?1",
            params![id, kind],
        )?;
    }
    insert_edition_change_codes(db, next_edition_year)
}

fn insert_edition_change_codes(db: &Db, next_edition_year: i32) -> rusqlite::Result<()> {
    for (id, code) in [
        (RETIRING_CODE, "DEMO-OLD"),
        (NEXT_EDITION_CODE, "DEMO-NEXT"),
    ] {
        db.conn().execute(
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
            params![id, DEMO_PRACTICE_ID, code],
        )?;
    }
    for (id, edition, is_retired, description) in [
        (
            RETIRING_CODE,
            DEMO_CODE_EDITION_YEAR,
            0,
            "Retiring code (last valid before the next edition)".to_string(),
        ),
        (
            RETIRING_CODE,
            next_edition_year,
            1,
            "Retiring code (retired in the next edition)".to_string(),
        ),
        (
            NEXT_EDITION_CODE,
            next_edition_year,
            0,
            "Replacement code (new in the next edition)".to_string(),
        ),
    ] {
        db.conn().execute(
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description, is_retired) \
             VALUES (?1, ?2, printf('%04d-01-01', ?2), ?3, ?4)",
            params![id, edition, description, is_retired],
        )?;
    }
    db.conn().execute(
        "INSERT INTO procedurecode_replacement (retired_code_id, replacement_code_id) \
         VALUES (?1, ?2)",
        params![RETIRING_CODE, NEXT_EDITION_CODE],
    )?;
    Ok(())
}

fn first_code_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(DEMO_CODE_EDITION_YEAR, 1, 1).unwrap_or(NaiveDate::MIN)
}

fn seed_recall_history(db: &Db, today: NaiveDate, patient_ids: &[String]) -> Result<(), DemoError> {
    db.conn().execute(
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, ?2)",
        params![DEMO_PRACTICE_ID, RECALL_INTERVAL_MONTHS],
    )?;
    for code in [
        PROPHY_CODE,
        CHILD_PROPHY_CODE,
        SRP_CODE,
        SCALING_CODE,
        PERIO_MAINTENANCE_CODE,
    ] {
        db.conn().execute(
            "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
            params![code],
        )?;
    }
    for (patient, months_ago) in RECALL_HISTORY {
        let on = today
            .checked_sub_months(Months::new(months_ago))
            .unwrap_or(today)
            .max(first_code_day());
        let chart_id = office_chart_id(db, &patient_ids[patient])?;
        perform(
            db,
            &chart_id,
            on,
            Performed {
                key: &format!("demo-recall-prophy-{patient}"),
                code: PROPHY_CODE,
                target: region("whole_mouth", None),
                material: None,
                alloy: None,
            },
        )?;
    }
    Ok(())
}

fn clinician_request<'a>(idempotency_key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: CLINICIAN_USER_ID,
        idempotency_key,
        request_hash: BOOKED_BY_REQUEST_HASH,
    }
}

fn office_chart_id(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
        [patient_id, OFFICE_CHART_ROLE],
        |row| row.get(0),
    )
}

fn tooth<'a>(number: &'a str, surfaces: Option<&'a str>) -> AnatomicalTargetInput<'a> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: Some(number),
        surfaces,
        region_kind: None,
        region: None,
    }
}

fn region<'a>(kind: &'a str, name: Option<&'a str>) -> AnatomicalTargetInput<'a> {
    AnatomicalTargetInput {
        numbering_system: if kind == "whole_mouth" {
            None
        } else {
            Some(UNIVERSAL)
        },
        tooth: None,
        surfaces: None,
        region_kind: Some(kind),
        region: name,
    }
}

struct Noted<'a> {
    key: &'a str,
    kind: FindingType,
    target: AnatomicalTargetInput<'a>,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
    missing_reason: Option<MissingReason>,
}

fn note(db: &Db, chart_id: &str, on: NaiveDate, noted: Noted<'_>) -> Result<(), DemoError> {
    clinical::record_finding(
        db,
        &clinician_request(noted.key),
        &RecordedFinding {
            chart_id,
            finding_type: noted.kind.as_str(),
            observed_on: on,
            target: Some(noted.target),
            material: noted.material,
            alloy: noted.alloy,
            label: None,
            missing_reason: noted.missing_reason,
            missing_tooth_override: None,
        },
    )?;
    Ok(())
}

struct Performed<'a> {
    key: &'a str,
    code: &'a str,
    target: AnatomicalTargetInput<'a>,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
}

fn perform(
    db: &Db,
    chart_id: &str,
    on: NaiveDate,
    performed: Performed<'_>,
) -> Result<(), DemoError> {
    clinical::complete_procedure(
        db,
        &clinician_request(performed.key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: performed.code,
            service_date: on,
            provider_id: DENTIST_ID,
            office_id: DEMO_OFFICE_ID,
            target: performed.target,
            plan_item_id: None,
            material: performed.material,
            alloy: performed.alloy,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )?;
    Ok(())
}

fn plain(key: &'static str, kind: FindingType, number: &'static str) -> Noted<'static> {
    Noted {
        key,
        kind,
        target: tooth(number, None),
        material: None,
        alloy: None,
        missing_reason: None,
    }
}

fn surfaced(
    key: &'static str,
    kind: FindingType,
    number: &'static str,
    surfaces: &'static str,
    material: Option<Material>,
) -> Noted<'static> {
    Noted {
        key,
        kind,
        target: tooth(number, Some(surfaces)),
        material,
        alloy: None,
        missing_reason: None,
    }
}

fn seed_visited_chart(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let pfm = Some(Material::PorcelainFusedToMetal);
    let noble = Some(AlloyGrade::HighNoble);
    note(
        db,
        &chart_id,
        previous_day(today),
        plain("demo-chart-earlier-fracture", FindingType::Fracture, "12"),
    )?;
    note(
        db,
        &chart_id,
        today,
        Noted {
            missing_reason: Some(MissingReason::Extracted),
            ..plain("demo-chart-missing", FindingType::Missing, "1")
        },
    )?;
    for noted in [
        plain("demo-chart-present", FindingType::Present, "51"),
        surfaced("demo-chart-caries", FindingType::Caries, "2", "O", None),
        plain("demo-chart-canal", FindingType::ExistingRootCanal, "3"),
        plain("demo-chart-post", FindingType::ExistingPostCore, "4"),
        Noted {
            material: Some(Material::PorcelainCeramic),
            ..plain("demo-chart-veneer", FindingType::ExistingVeneer, "8")
        },
        surfaced(
            "demo-chart-sealant",
            FindingType::ExistingSealant,
            "13",
            "O",
            None,
        ),
        surfaced(
            "demo-chart-amalgam",
            FindingType::ExistingRestoration,
            "14",
            "O",
            Some(Material::Amalgam),
        ),
        plain("demo-chart-fracture", FindingType::Fracture, "15"),
        plain("demo-chart-unerupted", FindingType::Unerupted, "16"),
        plain("demo-chart-impacted", FindingType::Impacted, "17"),
        plain("demo-chart-lesion", FindingType::PeriapicalLesion, "18"),
        Noted {
            material: pfm,
            alloy: noble,
            ..plain("demo-chart-crown", FindingType::ExistingCrown, "19")
        },
        plain("demo-chart-implant", FindingType::ExistingImplant, "30"),
        surfaced(
            "demo-chart-defective",
            FindingType::DefectiveRestoration,
            "31",
            "O",
            None,
        ),
        Noted {
            target: region("arch", Some("upper")),
            ..plain(
                "demo-chart-denture",
                FindingType::ExistingDenturePartial,
                "1",
            )
        },
        plain("demo-chart-unplaced", FindingType::ExistingRootCanal, "99"),
    ] {
        note(db, &chart_id, today, noted)?;
    }
    for performed in [
        Performed {
            key: "demo-chart-retainer-5",
            code: RETAINER_CODE,
            target: tooth("5", None),
            material: None,
            alloy: None,
        },
        Performed {
            key: "demo-chart-pontic-6",
            code: PONTIC_CODE,
            target: tooth("6", None),
            material: None,
            alloy: None,
        },
        Performed {
            key: "demo-chart-retainer-7",
            code: RETAINER_CODE,
            target: tooth("7", None),
            material: None,
            alloy: None,
        },
        Performed {
            key: "demo-chart-quadrant",
            code: QUADRANT_CODE,
            target: region("quadrant", Some("upper_right")),
            material: None,
            alloy: None,
        },
        Performed {
            key: "demo-chart-mouth",
            code: MOUTH_CODE,
            target: region("whole_mouth", None),
            material: None,
            alloy: None,
        },
    ] {
        perform(db, &chart_id, today, performed)?;
    }
    let items = [
        PlannedItem {
            procedure_code_id: RETAINER_CODE,
            phase: CURRENT_PHASE,
            target: Some(tooth("20", None)),
            material: pfm,
            alloy: noble,
        },
        PlannedItem {
            procedure_code_id: PONTIC_CODE,
            phase: CURRENT_PHASE,
            target: Some(tooth("21", None)),
            material: pfm,
            alloy: noble,
        },
        PlannedItem {
            procedure_code_id: RETAINER_CODE,
            phase: CURRENT_PHASE,
            target: Some(tooth("22", None)),
            material: pfm,
            alloy: noble,
        },
        PlannedItem {
            procedure_code_id: EXTRACTION_CODE,
            phase: CURRENT_PHASE,
            target: Some(tooth("32", None)),
            material: None,
            alloy: None,
        },
    ];
    plans::save_plan_version(
        db,
        &clinician_request("demo-chart-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chart_id,
            },
            label: PLAN_LABEL,
            items: &items,
        },
    )?;
    refer_extraction(db, &chart_id)
}

fn refer_extraction(db: &Db, chart_id: &str) -> Result<(), DemoError> {
    let item_id = chart_events::plan::current_plan_item_id_for_tooth(db, chart_id, REFERRED_TOOTH)?;
    plans::set_plan_item_referred(db, &clinician_request("demo-chart-refer"), &item_id, true)?;
    Ok(())
}

fn insert_standard_fees(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![
            STANDARD_SCHEDULE_ID,
            DEMO_PRACTICE_ID,
            STANDARD_SCHEDULE_NAME
        ],
    )?;
    db.conn().execute(
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        params![STANDARD_SCHEDULE_ID, DEMO_PRACTICE_ID],
    )?;
    for (code_id, amount_cents) in FEES {
        db.conn().execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, ?4)",
            params![STANDARD_SCHEDULE_ID, code_id, EFFECTIVE_FROM, amount_cents],
        )?;
    }
    Ok(())
}

fn seed_membership_plan(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![SMILE_CLUB_SCHEDULE_ID, DEMO_PRACTICE_ID, SMILE_CLUB_NAME],
    )?;
    for code_id in [PROPHY_CODE, EXAM_CODE, BITEWINGS_CODE] {
        db.conn().execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, 0)",
            params![SMILE_CLUB_SCHEDULE_ID, code_id, EFFECTIVE_FROM],
        )?;
    }
    db.conn().execute(
        "INSERT INTO discount_plan \
         (id, practice_id, name, fee_schedule_id, discount_percent, fee_procedure_code_id, fee_provider_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            SMILE_CLUB_PLAN_ID,
            DEMO_PRACTICE_ID,
            SMILE_CLUB_NAME,
            SMILE_CLUB_SCHEDULE_ID,
            SMILE_CLUB_DISCOUNT_PERCENT,
            MEMBERSHIP_CODE,
            DENTIST_ID,
        ],
    )?;
    Ok(())
}

fn billing_request<'a>(idempotency_key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: DEMO_BILLING_USER_ID,
        idempotency_key,
        request_hash: BOOKED_BY_REQUEST_HASH,
    }
}

fn manager_request<'a>(idempotency_key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: DEMO_MANAGER_USER_ID,
        idempotency_key,
        request_hash: BOOKED_BY_REQUEST_HASH,
    }
}

fn seed_paid_by_patient_then_carrier(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let (plan_id, carrier_id): (String, String) = db.conn().query_row(
        "SELECT id, carrier_id FROM insurance_plan ORDER BY id LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let coverage_id = registration::add_coverage(
        db,
        &billing_request("demo-money-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &plan_id,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: None,
            group_number: None,
            ordinal: CoverageOrdinal::Primary,
            effective_from: today,
            demote_existing_primary: false,
        },
    )?;
    perform(
        db,
        &chart_id,
        today,
        Performed {
            key: "demo-money-procedure",
            code: ROOT_CANAL_CODE,
            target: tooth(MONEY_TOOTH, None),
            material: None,
            alloy: None,
        },
    )?;
    let procedure_id: String = db.conn().query_row(
        "SELECT id FROM procedure WHERE chart_id = ?1",
        [&chart_id],
        |row| row.get(0),
    )?;
    let claim_id = claims::create_claim(
        db,
        &billing_request("demo-money-claim"),
        &NewClaim {
            chart_id: &chart_id,
            coverage_id: &coverage_id,
            procedure_ids: &[&procedure_id],
        },
    )?;
    charges::post_charge(db, &billing_request("demo-money-charge"), &procedure_id)?;
    receipts::post_receipt(
        db,
        &billing_request("demo-money-receipt"),
        &NewReceipt {
            office_id: DEMO_OFFICE_ID,
            payer_person_id: &person_id,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: MONEY_CHARGE_CODE_FEE_CENTS,
            allocations: &[NewAllocation {
                procedure_id: &procedure_id,
                amount_cents: MONEY_CHARGE_CODE_FEE_CENTS,
            }],
        },
    )?;
    let allocation_id: String = db.conn().query_row(
        "SELECT id FROM allocation WHERE procedure_id = ?1",
        [&procedure_id],
        |row| row.get(0),
    )?;
    receipts::unapply_allocation(
        db,
        &billing_request("demo-money-unapply"),
        &allocation_id,
        UNAPPLY_REASON,
    )?;
    claims::post_insurance_receipt(
        db,
        &billing_request("demo-money-insurer"),
        &NewInsuranceReceipt {
            office_id: DEMO_OFFICE_ID,
            carrier_id: &carrier_id,
            method: InsurerPaymentMethod::Check,
            amount_cents: MONEY_CHARGE_CODE_FEE_CENTS,
            allocations: &[ClaimAllocation {
                claim_id: &claim_id,
                procedure_id: &procedure_id,
                amount_cents: MONEY_CHARGE_CODE_FEE_CENTS,
            }],
        },
    )?;
    Ok(())
}

fn seed_deposited_payment_from_yesterday(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
) -> Result<(), DemoError> {
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    db.at_instant(seed_moment(previous_day(today)), |db| {
        receipts::post_receipt(
            db,
            &billing_request("demo-yesterday-cash"),
            &NewReceipt {
                office_id: DEMO_OFFICE_ID,
                payer_person_id: &person_id,
                method: Tender::Cash.as_str(),
                source: None,
                amount_cents: YESTERDAY_CASH_CENTS,
                allocations: &[],
            },
        )?;
        reports::post_deposit(
            db,
            &manager_request("demo-yesterday-deposit"),
            &NewDeposit {
                office_id: DEMO_OFFICE_ID,
                kind: DepositKind::Bank,
                amount_cents: YESTERDAY_CASH_CENTS,
                reason: None,
            },
        )
    })?;
    Ok(())
}

fn seed_billing_identifiers(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE practice SET billing_npi = ?1, tax_id = ?2 WHERE id = ?3",
        params![BILLING_NPI, TAX_ID, DEMO_PRACTICE_ID],
    )?;
    db.conn().execute(
        "UPDATE provider SET npi = ?1 WHERE id = ?2",
        params![TREATING_NPI, DENTIST_ID],
    )?;
    Ok(())
}

fn insert_allowed_fees(db: &Db) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![ALLOWED_SCHEDULE_ID, DEMO_PRACTICE_ID, ALLOWED_SCHEDULE_NAME],
    )?;
    for (code_id, amount_cents) in ALLOWED_FEES {
        db.conn().execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, ?4)",
            params![ALLOWED_SCHEDULE_ID, code_id, EFFECTIVE_FROM, amount_cents],
        )?;
    }
    db.conn().execute(
        "UPDATE insurance_plan SET allowed_fee_schedule_id = ?1 WHERE id = ?2",
        params![ALLOWED_SCHEDULE_ID, delta_plan_id(db)?],
    )?;
    Ok(())
}

fn delta_plan_id(db: &Db) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT plan.id FROM insurance_plan plan JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE carrier.name = ?1 AND plan.name = ?2",
        [CARRIERS[0], PLAN_NAMES[0]],
        |row| row.get(0),
    )
}

fn composite_plan_id(db: &Db) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT plan.id FROM insurance_plan plan JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE carrier.name = ?1 AND plan.name = ?2",
        [CARRIERS[0], COMPOSITE_PLAN_NAME],
        |row| row.get(0),
    )
}

fn seed_composite_plan(db: &Db) -> Result<(), DemoError> {
    db.conn().execute(
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![
            COMPOSITE_PLAN_SCHEDULE_ID,
            DEMO_PRACTICE_ID,
            COMPOSITE_PLAN_SCHEDULE_NAME
        ],
    )?;
    db.conn().execute(
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            COMPOSITE_PLAN_SCHEDULE_ID,
            COMPOSITE_CODE,
            EFFECTIVE_FROM,
            COMPOSITE_PLAN_FEE_CENTS
        ],
    )?;
    let carrier_id: String = db.conn().query_row(
        "SELECT id FROM carrier WHERE practice_id = ?1 AND name = ?2",
        params![DEMO_PRACTICE_ID, CARRIERS[0]],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, fee_schedule_id, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            carrier_id,
            COMPOSITE_PLAN_NAME,
            COMPOSITE_PLAN_SCHEDULE_ID,
            ALLOWED_SCHEDULE_ID
        ],
    )?;
    Ok(())
}

fn seed_ppo_50_plan(db: &Db) -> Result<(), DemoError> {
    let carrier_id: String = db.conn().query_row(
        "SELECT id FROM carrier WHERE practice_id = ?1 AND name = ?2",
        params![DEMO_PRACTICE_ID, CARRIERS[0]],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          coinsurance_kind, coinsurance_percent, deductible_kind, deductible_cents, \
          annual_max_kind) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'percent', 50, 'amount', 0, 'unlimited')",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            carrier_id,
            PPO_50_PLAN_NAME,
            ALLOWED_SCHEDULE_ID
        ],
    )?;
    Ok(())
}

fn seed_ppo_80_max_plan(db: &Db) -> Result<(), DemoError> {
    let carrier_id: String = db.conn().query_row(
        "SELECT id FROM carrier WHERE practice_id = ?1 AND name = ?2",
        params![DEMO_PRACTICE_ID, CARRIERS[0]],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          coinsurance_kind, coinsurance_percent, deductible_kind, deductible_cents, \
          annual_max_kind, annual_max_cents, family_annual_max_cents) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'percent', ?6, 'amount', ?7, 'amount', ?8, ?9)",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            carrier_id,
            PPO_80_MAX_PLAN_NAME,
            ALLOWED_SCHEDULE_ID,
            FULL_PICTURE_COINSURANCE_PERCENT,
            PPO_80_MAX_DEDUCTIBLE_CENTS,
            PPO_80_MAX_ANNUAL_MAX_CENTS,
            PPO_80_MAX_ANNUAL_MAX_CENTS * 2
        ],
    )?;
    Ok(())
}

fn seed_medicaid_plan(db: &Db) -> Result<(), DemoError> {
    let carrier_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![carrier_id, DEMO_PRACTICE_ID, MEDICAID_CARRIER_NAME],
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, is_medicaid) \
         VALUES (?1, ?2, ?3, ?4, 1)",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            carrier_id,
            MEDICAID_PLAN_NAME
        ],
    )?;
    Ok(())
}

fn seed_dhmo_plan(db: &Db) -> Result<(), DemoError> {
    db.conn().execute(
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![DHMO_SCHEDULE_ID, DEMO_PRACTICE_ID, DHMO_SCHEDULE_NAME],
    )?;
    let fees = [
        (PROPHY_CODE, 0),
        (CHILD_PROPHY_CODE, 0),
        (EXAM_CODE, 0),
        (BITEWINGS_CODE, 0),
        (COMPOSITE_CODE, 0),
        (CROWN_CODE, DHMO_CROWN_COPAY_CENTS),
    ];
    for (procedure_code_id, amount_cents) in fees {
        db.conn().execute(
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                DHMO_SCHEDULE_ID,
                procedure_code_id,
                EFFECTIVE_FROM,
                amount_cents
            ],
        )?;
    }
    let carrier_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        params![carrier_id, DEMO_PRACTICE_ID, DHMO_CARRIER_NAME],
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, plan_kind, monthly_capitation_cents, \
          allowed_fee_schedule_id, deductible_kind, deductible_cents, coinsurance_kind, \
          coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, ?4, 'dhmo', ?5, ?6, 'amount', 0, 'percent', 0, 'unlimited')",
        params![
            new_ulid(db)?,
            DEMO_PRACTICE_ID,
            carrier_id,
            DHMO_PLAN_NAME,
            DHMO_CAPITATION_CENTS,
            DHMO_SCHEDULE_ID
        ],
    )?;
    Ok(())
}

fn seed_crown_frequency_limit(db: &Db) -> Result<(), DemoError> {
    db.conn().execute(
        "INSERT INTO frequency_category_code (category, procedure_code_id) VALUES ('crown', ?1)",
        [CROWN_CODE],
    )?;
    db.conn().execute(
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, ?2, printf('%04d-01-01', ?2), 'Crown')",
        params![CROWN_CODE, CROWN_FIRST_EDITION_YEAR],
    )?;
    db.conn().execute(
        "INSERT INTO insurance_plan_frequency_limit \
         (insurance_plan_id, category, max_count, window_months, same_tooth) \
         SELECT id, 'crown', 1, ?3, 1 FROM insurance_plan WHERE practice_id = ?1 AND name = ?2",
        params![
            DEMO_PRACTICE_ID,
            PPO_80_MAX_PLAN_NAME,
            CROWN_LIMIT_WINDOW_MONTHS
        ],
    )?;
    Ok(())
}

fn seed_srp_attachment_rules(db: &Db) -> Result<(), DemoError> {
    for code_id in [SRP_CODE, SCALING_CODE] {
        db.conn().execute(
            "INSERT INTO insurance_plan_attachment_rule \
             (insurance_plan_id, procedure_code_id, required_kinds) \
             SELECT plan.id, ?3, 'perio_or_narrative' \
             FROM insurance_plan plan \
             JOIN carrier ON carrier.id = plan.carrier_id \
             WHERE plan.practice_id = ?1 AND carrier.name = ?2 AND plan.name = ?4",
            params![DEMO_PRACTICE_ID, CARRIERS[0], code_id, PLAN_NAMES[0]],
        )?;
    }
    Ok(())
}

fn seed_composite_coverage(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    registration::add_coverage(
        db,
        &billing_request("demo-composite-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &composite_plan_id(db)?,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(COMPOSITE_MEMBER_ID),
            group_number: None,
            ordinal: CoverageOrdinal::Primary,
            effective_from: today,
            demote_existing_primary: false,
        },
    )?;
    Ok(())
}

fn seed_claims_patient(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    insert_allowed_fees(db)?;
    let chart_id = office_chart_id(db, patient_id)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let plan_id = delta_plan_id(db)?;
    registration::add_coverage(
        db,
        &billing_request("demo-claims-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &plan_id,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(CLAIMS_MEMBER_ID),
            group_number: Some(CLAIMS_GROUP_NUMBER),
            ordinal: CoverageOrdinal::Primary,
            effective_from: today,
            demote_existing_primary: false,
        },
    )?;
    for (key, code, surfaces) in [
        ("demo-claims-crown", CROWN_CODE, None),
        ("demo-claims-buildup", BUILDUP_CODE, Some(BUILDUP_SURFACES)),
    ] {
        perform(
            db,
            &chart_id,
            today,
            Performed {
                key,
                code,
                target: tooth(CLAIMS_TOOTH, surfaces),
                material: None,
                alloy: None,
            },
        )?;
    }
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM procedure WHERE chart_id = ?1 ORDER BY id")?;
    let procedure_ids = statement
        .query_map([&chart_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (index, procedure_id) in procedure_ids.iter().enumerate() {
        charges::post_charge(
            db,
            &billing_request(&format!("demo-claims-charge-{index}")),
            procedure_id,
        )?;
    }
    Ok(())
}

fn seed_scrub_patient(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    db.conn().execute(
        "UPDATE insurance_plan SET filing_limit_days = ?1 WHERE id = ?2",
        params![FILING_LIMIT_DAYS, delta_plan_id(db)?],
    )?;
    let chart_id = office_chart_id(db, patient_id)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let aged_on = today
        .checked_sub_days(Days::new(AGED_PROCEDURE_DAYS))
        .unwrap_or(today)
        .max(first_code_day());
    registration::add_coverage(
        db,
        &billing_request("demo-scrub-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &delta_plan_id(db)?,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(SCRUB_MEMBER_ID),
            group_number: None,
            ordinal: CoverageOrdinal::Primary,
            effective_from: aged_on
                .checked_sub_days(Days::new(COVERAGE_LEAD_DAYS))
                .unwrap_or(aged_on),
            demote_existing_primary: false,
        },
    )?;
    for (key, code, target, on) in [
        (
            "demo-scrub-crown",
            CROWN_CODE,
            region("whole_mouth", None),
            today,
        ),
        (
            "demo-scrub-next-edition",
            NEXT_EDITION_CODE,
            tooth(SCRUB_TOOTH, None),
            today,
        ),
        (
            "demo-scrub-aged",
            BUILDUP_CODE,
            tooth(SCRUB_AGED_TOOTH, None),
            aged_on,
        ),
    ] {
        let entered_before_effective = code == NEXT_EDITION_CODE;
        if entered_before_effective {
            db.conn().execute(
                "INSERT INTO procedurecode_revision \
                 (procedure_code_id, edition, effective_from, description) \
                 VALUES (?1, ?2, printf('%04d-01-01', ?2), 'Entered before its effective date')",
                params![NEXT_EDITION_CODE, DEMO_CODE_EDITION_YEAR],
            )?;
        }
        perform(
            db,
            &chart_id,
            on,
            Performed {
                key,
                code,
                target,
                material: None,
                alloy: None,
            },
        )?;
        if entered_before_effective {
            db.conn().execute(
                "DELETE FROM procedurecode_revision WHERE procedure_code_id = ?1 AND edition = ?2",
                params![NEXT_EDITION_CODE, DEMO_CODE_EDITION_YEAR],
            )?;
        }
    }
    Ok(())
}

fn seed_acknowledged_claim(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let plan_id = delta_plan_id(db)?;
    let service_on = today
        .checked_sub_months(Months::new(ACKNOWLEDGED_CLAIM_SERVICE_MONTHS_AGO))
        .unwrap_or(today)
        .max(first_code_day());
    let acknowledged_on = today
        .checked_sub_days(Days::new(ACKNOWLEDGED_CLAIM_DAYS_AGO))
        .unwrap_or(today)
        .max(service_on);
    let effective_from = service_on
        .checked_sub_days(Days::new(COVERAGE_LEAD_DAYS))
        .unwrap_or(service_on);
    let coverage_id = registration::add_coverage(
        db,
        &billing_request("demo-acknowledged-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &plan_id,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(ACKNOWLEDGED_CLAIM_MEMBER_ID),
            group_number: Some(CLAIMS_GROUP_NUMBER),
            ordinal: CoverageOrdinal::Primary,
            effective_from,
            demote_existing_primary: false,
        },
    )?;
    let completed = clinical::complete_procedure(
        db,
        &clinician_request("demo-acknowledged-crown"),
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: CROWN_CODE,
            service_date: service_on,
            provider_id: DENTIST_ID,
            office_id: DEMO_OFFICE_ID,
            target: tooth(ACKNOWLEDGED_CLAIM_TOOTH, None),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )?;
    charges::post_charge(
        db,
        &billing_request("demo-acknowledged-charge"),
        &completed.procedure_id,
    )?;
    db.at_instant(seed_moment(acknowledged_on), |db| {
        let claim_id = claims::create_claim(
            db,
            &billing_request("demo-acknowledged-claim"),
            &NewClaim {
                chart_id: &chart_id,
                coverage_id: &coverage_id,
                procedure_ids: &[&completed.procedure_id],
            },
        )?;
        claims::submit_claim_clearinghouse(
            db,
            &billing_request("demo-acknowledged-submit"),
            &claim_id,
        )?;
        messaging::acknowledge_claim_outbox(db, &claim_id, ACKNOWLEDGED_CLAIM_REFERENCE)?;
        Ok::<(), DemoError>(())
    })
}

fn good_faith_visit_on(today: NaiveDate, open: &[Weekday]) -> NaiveDate {
    let target = today
        .checked_add_days(Days::new(GOOD_FAITH_VISIT_DAYS_AHEAD))
        .unwrap_or(today);
    first_open_on_or_after(target, open)
}

fn plan_item_for_code(
    db: &Db,
    version_id: &str,
    procedure_code_id: &str,
) -> Result<String, DemoError> {
    chart_events::plan::version_items(db, version_id)?
        .into_iter()
        .find(|item| item.procedure_code_id == procedure_code_id)
        .map(|item| item.id)
        .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows.into())
}

fn seed_good_faith_visit(
    db: &Db,
    today: NaiveDate,
    open: &[Weekday],
    patient_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    db.at_instant(seed_moment(today), |db| {
        let version_id = plans::save_plan_version(
            db,
            &clinician_request("demo-good-faith-plan"),
            &PlanVersion {
                plan: PlanTarget::NewPlan {
                    chart_id: &chart_id,
                },
                label: GOOD_FAITH_PLAN_LABEL,
                items: &[
                    PlannedItem {
                        procedure_code_id: CROWN_CODE,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(GOOD_FAITH_CROWN_TOOTH, None)),
                        material: None,
                        alloy: None,
                    },
                    PlannedItem {
                        procedure_code_id: BUILDUP_CODE,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(GOOD_FAITH_BUILDUP_TOOTH, None)),
                        material: None,
                        alloy: None,
                    },
                    PlannedItem {
                        procedure_code_id: ROOT_CANAL_CODE,
                        phase: CURRENT_PHASE + 1,
                        target: Some(tooth(GOOD_FAITH_ROOT_CANAL_TOOTH, None)),
                        material: None,
                        alloy: None,
                    },
                ],
            },
        )?
        .version_id;
        let visit = treatment(
            GOOD_FAITH_PATIENT,
            Chair::One,
            Kind::CrownEndo,
            GOOD_FAITH_VISIT_TIMES,
            Outcome::Booked,
        );
        book_visit(
            db,
            "demo-appointment-good-faith",
            good_faith_visit_on(today, open),
            &visit,
            patient_id,
            false,
        )?;
        let appointment_id = booked_id(db, "demo-appointment-good-faith")?;
        for (key, code) in [
            ("demo-good-faith-crown", CROWN_CODE),
            ("demo-good-faith-buildup", BUILDUP_CODE),
        ] {
            let item_id = plan_item_for_code(db, &version_id, code)?;
            plans::attach_to_appointment(
                db,
                &clinician_request(key),
                &Attachment {
                    appointment_id: &appointment_id,
                    item: AppointmentItem::PlanItem(&item_id),
                },
            )?;
        }
        Ok::<(), DemoError>(())
    })
}

fn seed_day_end(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let plan_id = delta_plan_id(db)?;
    let coverage_id = registration::add_coverage(
        db,
        &billing_request("demo-day-end-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &plan_id,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(CLAIMS_MEMBER_ID),
            group_number: None,
            ordinal: CoverageOrdinal::Primary,
            effective_from: today,
            demote_existing_primary: false,
        },
    )?;
    perform(
        db,
        &chart_id,
        today,
        Performed {
            key: "demo-day-end-crown",
            code: CROWN_CODE,
            target: tooth(CLAIMS_TOOTH, None),
            material: None,
            alloy: None,
        },
    )?;
    let procedure_id: String = db.conn().query_row(
        "SELECT id FROM procedure WHERE chart_id = ?1",
        [&chart_id],
        |row| row.get(0),
    )?;
    let claim_id = claims::create_claim(
        db,
        &billing_request("demo-day-end-claim"),
        &NewClaim {
            chart_id: &chart_id,
            coverage_id: &coverage_id,
            procedure_ids: &[&procedure_id],
        },
    )?;
    charges::post_charge(db, &billing_request("demo-day-end-charge"), &procedure_id)?;
    claims::submit_claim_paper(db, &billing_request("demo-day-end-submit"), &claim_id)?;
    claims::adjudicate_claim(
        db,
        &billing_request("demo-day-end-adjudicate"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: DAY_END_ALLOWED_CENTS,
            write_off_cents: DAY_END_WRITE_OFF_CENTS,
            insurer_cents: DAY_END_INSURER_CENTS,
            patient_cents: DAY_END_PATIENT_CENTS,
            open_cents: 0,
            reason_codes: &[],
        }],
    )?;
    let cash_receipt = |key: &str, amount_cents: i64| {
        receipts::post_receipt(
            db,
            &billing_request(key),
            &NewReceipt {
                office_id: DEMO_OFFICE_ID,
                payer_person_id: &person_id,
                method: Tender::Cash.as_str(),
                source: None,
                amount_cents,
                allocations: &[],
            },
        )
    };
    let paid = cash_receipt("demo-day-end-cash", DAY_END_CASH_CENTS)?;
    let wrong = cash_receipt("demo-day-end-wrong", DAY_END_MISTAKEN_CENTS)?;
    receipts::refund_receipt(
        db,
        &manager_request("demo-day-end-refund"),
        &paid,
        DAY_END_REFUND_CENTS,
        Tender::Check,
        DAY_END_REFUND_REASON,
    )?;
    let wrong_entry: String = db.conn().query_row(
        "SELECT journal_entry.id FROM receipt \
         JOIN journal_entry ON journal_entry.command_id = receipt.command_id \
         WHERE receipt.id = ?1",
        [&wrong],
        |row| row.get(0),
    )?;
    journal::reverse_entry_today(db, &manager_request("demo-day-end-reverse"), &wrong_entry)?;
    reports::post_deposit(
        db,
        &manager_request("demo-day-end-card-deposit"),
        &NewDeposit {
            office_id: DEMO_OFFICE_ID,
            kind: DepositKind::Card,
            amount_cents: DAY_END_CARD_DEPOSIT_CENTS,
            reason: None,
        },
    )?;
    reports::post_deposit(
        db,
        &manager_request("demo-day-end-deposit"),
        &NewDeposit {
            office_id: DEMO_OFFICE_ID,
            kind: DepositKind::Bank,
            amount_cents: DAY_END_BANK_DEPOSIT_CENTS,
            reason: Some(DAY_END_DEPOSIT_REASON),
        },
    )?;
    Ok(())
}

fn seed_full_picture(db: &Db, today: NaiveDate, patient_id: &str) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    seed_full_picture_coverage_and_balance(db, today, patient_id, &chart_id)?;
    seed_visited_chart(db, today, patient_id)?;
    seed_full_picture_perio(db, today, &chart_id)?;
    let last_recall_visit = today
        .checked_sub_months(Months::new(RECALL_INTERVAL_MONTHS))
        .and_then(|due| due.checked_add_days(Days::new(7 * RECALL_DUE_IN_WEEKS)))
        .unwrap_or(today)
        .max(first_code_day());
    perform(
        db,
        &chart_id,
        last_recall_visit,
        Performed {
            key: "demo-full-picture-prophy",
            code: PROPHY_CODE,
            target: region("whole_mouth", None),
            material: None,
            alloy: None,
        },
    )?;
    perform_on_recall_visit(db, &chart_id, last_recall_visit)?;
    seed_full_picture_lab_case(db, today, &chart_id)?;
    db.at_instant(seed_moment(today), |db| {
        history::record_problem(
            db,
            &clinician_request("demo-full-picture-condition"),
            &HistoryAction::Record {
                chart_id: &chart_id,
                details: EntryDetails {
                    name: FULL_PICTURE_CONDITION,
                    detail: Some(FULL_PICTURE_CONDITION_DETAIL),
                    source: None,
                },
            },
        )
    })?;
    let morning =
        local_time::resolve_local_instant(db, DEMO_OFFICE_ID, &format!("{today}T08:00:00"))?;
    db.at_instant(Utc.from_utc_datetime(&morning).fixed_offset(), |db| {
        for (flag, detail, key) in [
            (
                "premedication",
                "Amoxicillin 2 g, 1 hour before",
                "demo-full-picture-premedication",
            ),
            (
                "anticoagulant",
                "Warfarin",
                "demo-full-picture-anticoagulant",
            ),
            ("asa", "II", "demo-full-picture-asa"),
        ] {
            history::record_risk_flag(
                db,
                &clinician_request(key),
                &HistoryAction::Record {
                    chart_id: &chart_id,
                    details: EntryDetails {
                        name: flag,
                        detail: Some(detail),
                        source: None,
                    },
                },
            )?;
        }
        history::record_vital_sign(
            db,
            &clinician_request("demo-full-picture-blood-pressure"),
            &HistoryAction::Record {
                chart_id: &chart_id,
                details: EntryDetails {
                    name: "128/82",
                    detail: Some("72"),
                    source: None,
                },
            },
        )
    })?;
    seed_full_picture_history(db, today, &chart_id)?;
    seed_full_picture_notes(db, today, &chart_id)
}

fn perform_on_recall_visit(db: &Db, chart_id: &str, visit: NaiveDate) -> Result<(), DemoError> {
    let full_mouth_on = visit
        .checked_sub_months(Months::new(FULL_MOUTH_MONTHS_BEFORE_RECALL_VISIT))
        .unwrap_or(visit)
        .max(first_code_day());
    for (key, code, on) in [
        ("demo-full-picture-exam", EXAM_CODE, visit),
        ("demo-full-picture-bitewings", BITEWINGS_CODE, visit),
        ("demo-full-picture-fmx", FULL_MOUTH_CODE, full_mouth_on),
    ] {
        perform(
            db,
            chart_id,
            on,
            Performed {
                key,
                code,
                target: region("whole_mouth", None),
                material: None,
                alloy: None,
            },
        )?;
    }
    Ok(())
}

fn seed_full_picture_lab_case(db: &Db, today: NaiveDate, chart_id: &str) -> Result<(), DemoError> {
    let appointment_id = booked_id(db, "demo-appointment-today-0")?;
    let item_id = chart_events::plan::current_plan_item_id_for_tooth(db, chart_id, LAB_CASE_TOOTH)?;
    let days_ago = |days: u64| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    let lab_id: String = db.conn().query_row(
        "SELECT id FROM lab WHERE name = ?1",
        [LAB_CASE_LAB],
        |row| row.get(0),
    )?;
    db.at_instant(seed_moment(days_ago(LAB_CASE_SENT_DAYS_AGO)), |db| {
        lab_cases::send_lab_case(
            db,
            &clinician_request("demo-lab-case-send"),
            chart_id,
            &NewLabCase {
                plan_item_ids: std::slice::from_ref(&item_id),
                lab_id: &lab_id,
                provider_id: DENTIST_ID,
                material: LAB_CASE_MATERIAL,
                shade: Some(LAB_CASE_SHADE),
                impression_on: days_ago(LAB_CASE_SENT_DAYS_AGO),
                impression_method: ImpressionMethod::Impression,
                due_on: days_ago(LAB_CASE_DUE_DAYS_AGO),
                appointment_id: Some(&appointment_id),
            },
        )
    })?;
    let lab_case_id: String = db.conn().query_row(
        "SELECT lab_case_id FROM lab_case_item WHERE plan_item_id = ?1",
        [&item_id],
        |row| row.get(0),
    )?;
    db.at_instant(seed_moment(days_ago(LAB_CASE_RECEIVED_DAYS_AGO)), |db| {
        lab_cases::receive_lab_case(
            db,
            &clinician_request("demo-lab-case-receive"),
            chart_id,
            &lab_case_id,
        )
    })?;
    Ok(())
}

fn subtract_business_days(from: NaiveDate, days: u32) -> NaiveDate {
    let mut current = from;
    let mut remaining = days;
    while remaining > 0 {
        current = current.checked_sub_days(Days::new(1)).unwrap_or(current);
        if !matches!(current.weekday(), Weekday::Sat | Weekday::Sun) {
            remaining -= 1;
        }
    }
    current
}

fn seed_crown_lab_case(
    db: &Db,
    patient_id: &str,
    lab_id: &str,
    tooth_number: &str,
    sent_on: NaiveDate,
    key_prefix: &str,
) -> Result<(String, String), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let due_on = add_business_days(sent_on, LAB_CASE_TURNAROUND_DAYS as u32, &BTreeSet::new());
    db.at_instant(seed_moment(sent_on), |db| {
        plans::save_plan_version(
            db,
            &clinician_request(&format!("{key_prefix}-plan")),
            &PlanVersion {
                plan: PlanTarget::NewPlan {
                    chart_id: &chart_id,
                },
                label: PLAN_LABEL,
                items: &[PlannedItem {
                    procedure_code_id: CROWN_CODE,
                    phase: CURRENT_PHASE,
                    target: Some(tooth(tooth_number, None)),
                    material: None,
                    alloy: None,
                }],
            },
        )?;
        let item_id =
            chart_events::plan::current_plan_item_id_for_tooth(db, &chart_id, tooth_number)?;
        lab_cases::send_lab_case(
            db,
            &clinician_request(&format!("{key_prefix}-send")),
            &chart_id,
            &NewLabCase {
                plan_item_ids: std::slice::from_ref(&item_id),
                lab_id,
                provider_id: DENTIST_ID,
                material: LAB_CASE_MATERIAL,
                shade: Some(LAB_CASE_SHADE),
                impression_on: sent_on,
                impression_method: ImpressionMethod::Scan,
                due_on,
                appointment_id: None,
            },
        )?;
        let lab_case_id: String = db.conn().query_row(
            "SELECT lab_case_id FROM lab_case_item WHERE plan_item_id = ?1",
            [&item_id],
            |row| row.get(0),
        )?;
        Ok::<_, DemoError>((chart_id.clone(), lab_case_id))
    })
}

fn seed_lab_worklist_cases(
    db: &Db,
    today: NaiveDate,
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let lab_id: String = db.conn().query_row(
        "SELECT id FROM lab WHERE name = ?1",
        [LAB_CASE_LAB],
        |row| row.get(0),
    )?;
    let days_ago = |days: u64| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    let stalled_sent_on = subtract_business_days(today, STALLED_LAB_BUSINESS_DAYS_AGO);
    seed_crown_lab_case(
        db,
        &patient_ids[STALLED_LAB_PATIENT],
        &lab_id,
        STALLED_LAB_TOOTH,
        stalled_sent_on,
        "demo-lab-stalled",
    )?;
    let (uninvoiced_chart, uninvoiced_case) = seed_crown_lab_case(
        db,
        &patient_ids[UNINVOICED_LAB_PATIENT],
        &lab_id,
        UNINVOICED_LAB_TOOTH,
        days_ago(UNINVOICED_LAB_SENT_DAYS_AGO),
        "demo-lab-uninvoiced",
    )?;
    db.at_instant(
        seed_moment(days_ago(UNINVOICED_LAB_RECEIVED_DAYS_AGO)),
        |db| {
            lab_cases::receive_lab_case(
                db,
                &clinician_request("demo-lab-uninvoiced-receive"),
                &uninvoiced_chart,
                &uninvoiced_case,
            )
        },
    )?;
    let (invoiced_chart, invoiced_case) = seed_crown_lab_case(
        db,
        &patient_ids[INVOICED_LAB_PATIENT],
        &lab_id,
        INVOICED_LAB_TOOTH,
        days_ago(INVOICED_LAB_SENT_DAYS_AGO),
        "demo-lab-invoiced",
    )?;
    db.at_instant(
        seed_moment(days_ago(INVOICED_LAB_RECEIVED_DAYS_AGO)),
        |db| {
            lab_cases::receive_lab_case(
                db,
                &clinician_request("demo-lab-invoiced-receive"),
                &invoiced_chart,
                &invoiced_case,
            )
        },
    )?;
    db.at_instant(seed_moment(today), |db| {
        lab_cases::record_lab_invoice(
            db,
            &clinician_request("demo-lab-invoiced-invoice"),
            &invoiced_chart,
            &invoiced_case,
            INVOICED_LAB_CENTS,
            Some(INVOICED_LAB_NUMBER),
        )
    })?;
    seed_late_bridge_case(db, today, &patient_ids[LATE_BRIDGE_PATIENT], &lab_id)?;
    Ok(())
}

fn seed_late_bridge_case(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
    lab_id: &str,
) -> Result<(), DemoError> {
    let chart_id = office_chart_id(db, patient_id)?;
    let seat_id = booked_id(db, "demo-appointment-tomorrow-6")?;
    let sent_on = subtract_business_days(today, LAB_CASE_TURNAROUND_DAYS as u32);
    let shipped_on = today
        .checked_sub_days(Days::new(LATE_BRIDGE_SHIPPED_DAYS_AGO))
        .unwrap_or(today);
    let lab_case_id = db.at_instant(seed_moment(sent_on), |db| {
        plans::save_plan_version(
            db,
            &clinician_request("demo-lab-late-bridge-plan"),
            &PlanVersion {
                plan: PlanTarget::NewPlan {
                    chart_id: &chart_id,
                },
                label: PLAN_LABEL,
                items: &[
                    PlannedItem {
                        procedure_code_id: RETAINER_CODE,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(LATE_BRIDGE_TEETH[0], None)),
                        material: None,
                        alloy: None,
                    },
                    PlannedItem {
                        procedure_code_id: PONTIC_CODE,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(LATE_BRIDGE_TEETH[1], None)),
                        material: None,
                        alloy: None,
                    },
                    PlannedItem {
                        procedure_code_id: RETAINER_CODE,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(LATE_BRIDGE_TEETH[2], None)),
                        material: None,
                        alloy: None,
                    },
                ],
            },
        )?;
        let item_ids: Vec<String> = LATE_BRIDGE_TEETH
            .iter()
            .map(|number| chart_events::plan::current_plan_item_id_for_tooth(db, &chart_id, number))
            .collect::<rusqlite::Result<_>>()?;
        let case_id = lab_cases::send_lab_case(
            db,
            &clinician_request("demo-lab-late-bridge-send"),
            &chart_id,
            &NewLabCase {
                plan_item_ids: &item_ids,
                lab_id,
                provider_id: DENTIST_ID,
                material: LAB_CASE_MATERIAL,
                shade: Some(LAB_CASE_SHADE),
                impression_on: sent_on,
                impression_method: ImpressionMethod::Scan,
                due_on: today,
                appointment_id: Some(&seat_id),
            },
        )?;
        Ok::<_, DemoError>(case_id)
    })?;
    db.at_instant(seed_moment(shipped_on), |db| {
        lab_cases::advance_lab_case(
            db,
            &clinician_request("demo-lab-late-bridge-ship"),
            &chart_id,
            &lab_case_id,
            LabCaseAdvance::Shipped,
        )
    })?;
    Ok(())
}

fn seed_moment(on: NaiveDate) -> DateTime<FixedOffset> {
    let at = on.and_time(NaiveTime::from_hms_opt(SEED_MOMENT_HOUR, 0, 0).unwrap_or_default());
    Utc.from_utc_datetime(&at).fixed_offset()
}

fn seed_full_picture_history(db: &Db, today: NaiveDate, chart_id: &str) -> Result<(), DemoError> {
    let reviewed_on = today
        .checked_sub_months(Months::new(HISTORY_REVIEW_MONTHS_AGO))
        .unwrap_or(today);
    db.at_instant(seed_moment(reviewed_on), |db| {
        history::record_allergy(
            db,
            &clinician_request("demo-full-picture-allergy"),
            &AllergyAction::Entry(HistoryAction::Record {
                chart_id,
                details: EntryDetails {
                    name: ALLERGEN,
                    detail: Some(ALLERGY_REACTION),
                    source: None,
                },
            }),
        )?;
        history::record_medication(
            db,
            &clinician_request("demo-full-picture-medication"),
            &HistoryAction::Record {
                chart_id,
                details: EntryDetails {
                    name: MEDICATION,
                    detail: Some(MEDICATION_DOSE),
                    source: None,
                },
            },
        )?;
        history::review_history(
            db,
            &clinician_request("demo-full-picture-review"),
            chart_id,
            &ReviewDetails {
                lists: &[HistoryKind::Allergy, HistoryKind::Medication],
                patient_confirmed: false,
                appointment_id: None,
            },
        )
    })?;
    Ok(())
}

fn seed_full_picture_notes(db: &Db, today: NaiveDate, chart_id: &str) -> Result<(), DemoError> {
    let signed_on = today
        .checked_sub_days(Days::new(7 * SIGNED_NOTE_WEEKS_AGO))
        .unwrap_or(today);
    db.at_instant(seed_moment(signed_on), |db| {
        let note_id = write_note(
            db,
            "demo-full-picture-note-signed",
            chart_id,
            SIGNED_NOTE_BODY,
            &[SIGNED_NOTE_TOOTH],
        )?;
        let revision_hash = current_revision_hash(db, chart_id, &note_id)?;
        notes::sign_note(
            db,
            &clinician_request("demo-full-picture-note-sign"),
            &NoteSignature {
                note_id: &note_id,
                revision_hash: &revision_hash,
            },
        )?;
        Ok::<(), DemoError>(())
    })?;
    db.at_instant(seed_moment(today), |db| {
        write_note(
            db,
            "demo-full-picture-note-today",
            chart_id,
            TODAY_NOTE_BODY,
            &[],
        )
    })?;
    Ok(())
}

fn write_note(
    db: &Db,
    key: &str,
    chart_id: &str,
    body: &str,
    teeth: &[&str],
) -> Result<String, DemoError> {
    let note_id = notes::add_note_revision(
        db,
        &clinician_request(key),
        &NewRevision::First { chart_id, body },
        &RevisionDetails {
            teeth,
            ..RevisionDetails::default()
        },
    )?;
    Ok(note_id)
}

fn current_revision_hash(db: &Db, chart_id: &str, note_id: &str) -> Result<String, DemoError> {
    let listed = notes::chart_notes(
        db,
        &Reader {
            user_id: CLINICIAN_USER_ID,
        },
        chart_id,
    )?;
    listed
        .into_iter()
        .find(|note| note.id == note_id)
        .map(|note| note.revision_hash)
        .ok_or(DemoError::Database(rusqlite::Error::QueryReturnedNoRows))
}

fn seed_full_picture_coverage_and_balance(
    db: &Db,
    today: NaiveDate,
    patient_id: &str,
    chart_id: &str,
) -> Result<(), DemoError> {
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let plan_id: String = db.conn().query_row(
        "SELECT plan.id FROM insurance_plan plan JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE carrier.name = ?1 AND plan.name = ?2",
        [CARRIERS[FULL_PICTURE_CARRIER], PLAN_NAMES[0]],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "UPDATE insurance_plan SET annual_max_kind = 'amount', annual_max_cents = ?1, \
         deductible_kind = 'amount', deductible_cents = ?2, \
         coinsurance_kind = 'percent', coinsurance_percent = ?3 WHERE id = ?4",
        params![
            FULL_PICTURE_ANNUAL_MAX_CENTS,
            FULL_PICTURE_DEDUCTIBLE_CENTS,
            FULL_PICTURE_COINSURANCE_PERCENT,
            plan_id
        ],
    )?;
    let quadrant_on = today
        .checked_sub_days(Days::new(7 * FULL_PICTURE_LAST_EXAM_WEEKS_AGO))
        .unwrap_or(today)
        .max(first_code_day())
        .max(benefit_year::year_start(
            today,
            FULL_PICTURE_BENEFIT_YEAR_START_MONTH,
        ));
    let coverage_id = registration::add_coverage(
        db,
        &billing_request("demo-full-picture-coverage"),
        &NewCoverage {
            patient_id,
            insurance_plan_id: &plan_id,
            subscriber_person_id: &person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some(FULL_PICTURE_MEMBER_ID),
            group_number: Some(FULL_PICTURE_GROUP_NUMBER),
            ordinal: CoverageOrdinal::Primary,
            effective_from: quadrant_on,
            demote_existing_primary: false,
        },
    )?;
    perform(
        db,
        chart_id,
        quadrant_on,
        Performed {
            key: "demo-full-picture-quadrant",
            code: QUADRANT_CODE,
            target: region("quadrant", Some("lower_left")),
            material: None,
            alloy: None,
        },
    )?;
    let procedure_id: String = db.conn().query_row(
        "SELECT id FROM procedure WHERE chart_id = ?1 AND procedure_code_id = ?2 \
         ORDER BY service_date LIMIT 1",
        params![chart_id, QUADRANT_CODE],
        |row| row.get(0),
    )?;
    let claim_id = claims::create_claim(
        db,
        &billing_request("demo-full-picture-claim"),
        &NewClaim {
            chart_id,
            coverage_id: &coverage_id,
            procedure_ids: &[&procedure_id],
        },
    )?;
    charges::post_charge(
        db,
        &billing_request("demo-full-picture-charge"),
        &procedure_id,
    )?;
    claims::submit_claim_paper(db, &billing_request("demo-full-picture-submit"), &claim_id)?;
    Ok(())
}

const LAST_EXAM_KEY: &str = "demo-full-picture-perio-last";

fn seed_full_picture_perio(db: &Db, today: NaiveDate, chart_id: &str) -> Result<(), DemoError> {
    let first_exam_on = today
        .checked_sub_months(Months::new(FULL_PICTURE_FIRST_EXAM_MONTHS_AGO))
        .unwrap_or(today);
    let last_exam_on = today
        .checked_sub_days(Days::new(7 * FULL_PICTURE_LAST_EXAM_WEEKS_AGO))
        .unwrap_or(today);
    let all_sites = PerioSite::ALL;
    let mid_buccal = [PerioSite::Buccal];
    let distal_buccal = [PerioSite::DistoBuccal];
    let exams = [
        (
            "demo-full-picture-perio-first",
            first_exam_on,
            4,
            5,
            1,
            5,
            2,
        ),
        (LAST_EXAM_KEY, last_exam_on, 3, 5, 3, 6, 3),
    ];
    for (key, exam_on, base_depth, buccal_depth, buccal_recession, distal_depth, stage) in exams {
        let exam_id = perio::record_perio_readings(
            db,
            &clinician_request(key),
            &NewPerioExam {
                chart_id,
                exam_on,
                entries: &[
                    PerioEntry {
                        teeth: ToothRange { first: 2, last: 4 },
                        sites: &all_sites,
                        depth_mm: Some(base_depth),
                        bleeding: None,
                        suppuration: None,
                        recession_mm: None,
                        fill_empty_only: false,
                        under_threshold: false,
                        mobility: None,
                        furcation: None,
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    },
                    PerioEntry {
                        teeth: ToothRange { first: 3, last: 3 },
                        sites: &mid_buccal,
                        depth_mm: Some(buccal_depth),
                        bleeding: Some(true),
                        suppuration: None,
                        recession_mm: Some(buccal_recession),
                        fill_empty_only: false,
                        under_threshold: false,
                        mobility: None,
                        furcation: None,
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    },
                    PerioEntry {
                        teeth: ToothRange { first: 4, last: 4 },
                        sites: &distal_buccal,
                        depth_mm: Some(distal_depth),
                        bleeding: Some(true),
                        suppuration: None,
                        recession_mm: None,
                        fill_empty_only: false,
                        under_threshold: false,
                        mobility: None,
                        furcation: None,
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    },
                ],
            },
        )?;
        perio::stage_perio_exam(
            db,
            &clinician_request(&format!("{key}-stage")),
            &exam_id,
            stage,
            PerioGrade::B,
        )?;
        if key == LAST_EXAM_KEY {
            perio::add_perio_readings(
                db,
                &clinician_request(&format!("{key}-mobility-furcation")),
                &exam_id,
                &[
                    PerioEntry {
                        teeth: ToothRange { first: 3, last: 3 },
                        sites: &mid_buccal,
                        depth_mm: None,
                        bleeding: None,
                        suppuration: None,
                        recession_mm: None,
                        fill_empty_only: false,
                        under_threshold: false,
                        mobility: None,
                        furcation: Some(2),
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    },
                    PerioEntry {
                        teeth: ToothRange { first: 3, last: 3 },
                        sites: &[],
                        depth_mm: None,
                        bleeding: None,
                        suppuration: None,
                        recession_mm: None,
                        fill_empty_only: false,
                        under_threshold: false,
                        mobility: Some(1),
                        furcation: None,
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    },
                ],
            )?;
        }
    }
    Ok(())
}

fn seed_predeterminations(
    db: &Db,
    today: NaiveDate,
    patient_ids: &[String],
) -> Result<(), DemoError> {
    let plan_id = delta_plan_id(db)?;
    db.conn().execute(
        "UPDATE insurance_plan SET predetermination_turnaround_days = ?1 WHERE id = ?2",
        params![PREDETERMINATION_TURNAROUND_DAYS, plan_id],
    )?;
    let samples = [
        (
            PREDET_OVERDUE_PATIENT,
            "overdue",
            PREDET_OVERDUE_MEMBER_ID,
            PREDET_OVERDUE_DAYS_AGO,
            CROWN_CODE,
            PREDET_OVERDUE_TOOTH,
            "Full-coverage crown for fractured mesiolingual cusp on tooth 14.",
        ),
        (
            PREDET_PENDING_PATIENT,
            "pending",
            PREDET_PENDING_MEMBER_ID,
            PREDET_PENDING_DAYS_AGO,
            ROOT_CANAL_CODE,
            PREDET_PENDING_TOOTH,
            "Endodontic therapy for irreversible pulpitis on tooth 19.",
        ),
    ];
    for (patient_index, tag, member_id, days_ago, code, tooth_num, narrative) in samples {
        let patient_id = &patient_ids[patient_index];
        let chart_id = office_chart_id(db, patient_id)?;
        let person_id: String = db.conn().query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )?;
        let sent_on = today
            .checked_sub_days(Days::new(days_ago))
            .unwrap_or(today)
            .max(first_code_day());
        let effective_from = sent_on
            .checked_sub_days(Days::new(COVERAGE_LEAD_DAYS))
            .unwrap_or(sent_on);
        let coverage_id = registration::add_coverage(
            db,
            &billing_request(&format!("demo-predet-{tag}-coverage")),
            &NewCoverage {
                patient_id,
                insurance_plan_id: &plan_id,
                subscriber_person_id: &person_id,
                subscriber_relationship: SubscriberRelationship::SelfSubscriber,
                member_id: Some(member_id),
                group_number: Some(CLAIMS_GROUP_NUMBER),
                ordinal: CoverageOrdinal::Primary,
                effective_from,
                demote_existing_primary: false,
            },
        )?;
        db.at_instant(seed_moment(sent_on), |db| {
            plans::save_plan_version(
                db,
                &clinician_request(&format!("demo-predet-{tag}-plan")),
                &PlanVersion {
                    plan: PlanTarget::NewPlan {
                        chart_id: &chart_id,
                    },
                    label: "Predetermination treatment",
                    items: &[PlannedItem {
                        procedure_code_id: code,
                        phase: CURRENT_PHASE,
                        target: Some(tooth(tooth_num, None)),
                        material: None,
                        alloy: None,
                    }],
                },
            )?;
            let item_id =
                chart_events::plan::current_plan_item_id_for_tooth(db, &chart_id, tooth_num)?;
            predeterminations::request_predetermination(
                db,
                &billing_request(&format!("demo-predet-{tag}-request")),
                &NewPredeterminationRequest {
                    patient_id,
                    coverage_id: &coverage_id,
                    plan_item_ids: &[&item_id],
                    document_ids: &[],
                    narrative,
                },
            )?;
            Ok::<(), DemoError>(())
        })?;
    }
    Ok(())
}
