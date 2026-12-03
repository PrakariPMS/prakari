use chrono::NaiveDate;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

use crate::clinical::{AnatomicalTargetInput, CompletedProcedure, RecordedFinding};
use crate::clinical_corrections::ClinicalStream;
use crate::dates::{date_text, parse_date};
use crate::documents::DocumentKind;
use crate::finding_types::{AlloyGrade, Material, MissingReason};
use crate::history::HistoryKind;
use crate::lab_cases::{ImpressionMethod, LabCaseAdvance};
use crate::perio::{CarriedPerioExam, NewPerioExam, PerioEntry, PerioGrade, PerioSite, ToothRange};
use crate::plans::PlannedItem;

mod iso_date {
    use super::*;

    pub fn serialize<S: Serializer>(date: &NaiveDate, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&date_text(*date))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NaiveDate, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_date(&text).ok_or_else(|| D::Error::custom(format!("not a YYYY-MM-DD date: {text}")))
    }
}

mod iso_date_option {
    use super::*;

    pub fn serialize<S: Serializer>(
        date: &Option<NaiveDate>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match date {
            Some(date) => serializer.serialize_str(&date_text(*date)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<NaiveDate>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| {
                parse_date(&text)
                    .ok_or_else(|| D::Error::custom(format!("not a YYYY-MM-DD date: {text}")))
            })
            .transpose()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AnatomicalTargetPayload {
    pub numbering_system: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
}

impl AnatomicalTargetPayload {
    pub fn as_core(&self) -> AnatomicalTargetInput<'_> {
        AnatomicalTargetInput {
            numbering_system: self.numbering_system.as_deref(),
            tooth: self.tooth.as_deref(),
            surfaces: self.surfaces.as_deref(),
            region_kind: self.region_kind.as_deref(),
            region: self.region.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordedFindingPayload {
    pub chart_id: String,
    pub finding_type: String,
    #[serde(with = "iso_date")]
    #[ts(type = "string")]
    pub observed_on: NaiveDate,
    pub target: Option<AnatomicalTargetPayload>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub label: Option<String>,
    pub missing_reason: Option<MissingReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub missing_tooth_override: Option<String>,
}

impl RecordedFindingPayload {
    pub fn as_core(&self) -> RecordedFinding<'_> {
        RecordedFinding {
            chart_id: &self.chart_id,
            finding_type: &self.finding_type,
            observed_on: self.observed_on,
            target: self.target.as_ref().map(AnatomicalTargetPayload::as_core),
            material: self.material,
            alloy: self.alloy,
            label: self.label.as_deref(),
            missing_reason: self.missing_reason,
            missing_tooth_override: self.missing_tooth_override.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PlannedItemPayload {
    pub procedure_code_id: String,
    pub phase: i64,
    pub target: Option<AnatomicalTargetPayload>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
}

impl PlannedItemPayload {
    pub fn as_core(&self) -> PlannedItem<'_> {
        PlannedItem {
            procedure_code_id: &self.procedure_code_id,
            phase: self.phase,
            target: self.target.as_ref().map(AnatomicalTargetPayload::as_core),
            material: self.material,
            alloy: self.alloy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CompletedProcedurePayload {
    pub chart_id: String,
    pub procedure_code_id: String,
    #[serde(with = "iso_date")]
    #[ts(type = "string")]
    pub service_date: NaiveDate,
    pub provider_id: String,
    pub office_id: String,
    pub target: AnatomicalTargetPayload,
    pub plan_item_id: Option<String>,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub missing_tooth_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub appointment_id: Option<String>,
}

impl CompletedProcedurePayload {
    pub fn as_core(&self) -> CompletedProcedure<'_> {
        CompletedProcedure {
            chart_id: &self.chart_id,
            procedure_code_id: &self.procedure_code_id,
            service_date: self.service_date,
            provider_id: &self.provider_id,
            office_id: &self.office_id,
            target: self.target.as_core(),
            plan_item_id: self.plan_item_id.as_deref(),
            material: self.material,
            alloy: self.alloy,
            missing_tooth_override: self.missing_tooth_override.as_deref(),
            appointment_id: self.appointment_id.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PerioEntryPayload {
    pub teeth: ToothRange,
    pub sites: Vec<PerioSite>,
    pub depth_mm: Option<u8>,
    pub bleeding: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub suppuration: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recession_mm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fill_empty_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub under_threshold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mobility: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub furcation: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mgj_mm: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mucogingival_defect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub plaque: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub calculus: Option<bool>,
}

impl PerioEntryPayload {
    pub fn as_core(&self) -> PerioEntry<'_> {
        PerioEntry {
            teeth: self.teeth,
            sites: &self.sites,
            depth_mm: self.depth_mm,
            bleeding: self.bleeding,
            suppuration: self.suppuration,
            recession_mm: self.recession_mm,
            fill_empty_only: self.fill_empty_only.unwrap_or(false),
            under_threshold: self.under_threshold.unwrap_or(false),
            mobility: self.mobility,
            furcation: self.furcation,
            mgj_mm: self.mgj_mm,
            mucogingival_defect: self.mucogingival_defect,
            plaque: self.plaque,
            calculus: self.calculus,
        }
    }

    pub fn all_as_core(entries: &[PerioEntryPayload]) -> Vec<PerioEntry<'_>> {
        entries.iter().map(PerioEntryPayload::as_core).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct NewPerioExamPayload {
    pub chart_id: String,
    #[serde(with = "iso_date")]
    #[ts(type = "string")]
    pub exam_on: NaiveDate,
    pub entries: Vec<PerioEntryPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolve_conflict: Option<bool>,
}

impl NewPerioExamPayload {
    pub fn as_core<'a>(&'a self, entries: &'a [PerioEntry<'a>]) -> NewPerioExam<'a> {
        NewPerioExam {
            chart_id: &self.chart_id,
            exam_on: self.exam_on,
            entries,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CarriedPerioExamPayload {
    pub chart_id: String,
    #[serde(with = "iso_date")]
    #[ts(type = "string")]
    pub exam_on: NaiveDate,
    pub from_exam_id: String,
}

impl CarriedPerioExamPayload {
    pub fn as_core(&self) -> CarriedPerioExam<'_> {
        CarriedPerioExam {
            chart_id: &self.chart_id,
            exam_on: self.exam_on,
            from_exam_id: &self.from_exam_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub enum PerioGradePayload {
    A,
    B,
    C,
}

impl PerioGradePayload {
    pub fn as_core(self) -> PerioGrade {
        match self {
            PerioGradePayload::A => PerioGrade::A,
            PerioGradePayload::B => PerioGrade::B,
            PerioGradePayload::C => PerioGrade::C,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClinicalStreamPayload {
    Procedure(String),
    Finding(String),
    PerioExam(String),
}

impl ClinicalStreamPayload {
    pub fn as_core(&self) -> ClinicalStream<'_> {
        match self {
            ClinicalStreamPayload::Procedure(id) => ClinicalStream::Procedure(id),
            ClinicalStreamPayload::Finding(id) => ClinicalStream::Finding(id),
            ClinicalStreamPayload::PerioExam(id) => ClinicalStream::PerioExam(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKindPayload {
    Allergy,
    Medication,
    Problem,
    RiskFlag,
    VitalSign,
}

impl HistoryKindPayload {
    pub fn as_core(self) -> HistoryKind {
        match self {
            HistoryKindPayload::Allergy => HistoryKind::Allergy,
            HistoryKindPayload::Medication => HistoryKind::Medication,
            HistoryKindPayload::Problem => HistoryKind::Problem,
            HistoryKindPayload::RiskFlag => HistoryKind::RiskFlag,
            HistoryKindPayload::VitalSign => HistoryKind::VitalSign,
        }
    }

    pub fn all_as_core(kinds: &[HistoryKindPayload]) -> Vec<HistoryKind> {
        kinds.iter().map(|kind| kind.as_core()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKindPayload {
    Radiograph,
    Photo,
    Scan,
    Form,
    PerioChart,
    Narrative,
    InsuranceCard,
    Cbct,
    Other,
}

impl DocumentKindPayload {
    pub fn as_core(self) -> DocumentKind {
        match self {
            DocumentKindPayload::Radiograph => DocumentKind::Radiograph,
            DocumentKindPayload::Photo => DocumentKind::Photo,
            DocumentKindPayload::Scan => DocumentKind::Scan,
            DocumentKindPayload::Form => DocumentKind::Form,
            DocumentKindPayload::PerioChart => DocumentKind::PerioChart,
            DocumentKindPayload::Narrative => DocumentKind::Narrative,
            DocumentKindPayload::InsuranceCard => DocumentKind::InsuranceCard,
            DocumentKindPayload::Cbct => DocumentKind::Cbct,
            DocumentKindPayload::Other => DocumentKind::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ImpressionMethodPayload {
    Impression,
    Scan,
}

impl ImpressionMethodPayload {
    pub fn as_core(self) -> ImpressionMethod {
        match self {
            ImpressionMethodPayload::Impression => ImpressionMethod::Impression,
            ImpressionMethodPayload::Scan => ImpressionMethod::Scan,
        }
    }
}

impl From<ImpressionMethod> for ImpressionMethodPayload {
    fn from(method: ImpressionMethod) -> Self {
        match method {
            ImpressionMethod::Impression => ImpressionMethodPayload::Impression,
            ImpressionMethod::Scan => ImpressionMethodPayload::Scan,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LabCaseAdvancePayload {
    AtLab,
    Shipped,
}

impl LabCaseAdvancePayload {
    pub fn as_core(self) -> LabCaseAdvance {
        match self {
            LabCaseAdvancePayload::AtLab => LabCaseAdvance::AtLab,
            LabCaseAdvancePayload::Shipped => LabCaseAdvance::Shipped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum CoreCommandPayload {
    RecordFinding {
        input: RecordedFindingPayload,
    },
    PlanItems {
        items: Vec<PlannedItemPayload>,
    },
    RecordCompletedProcedure {
        input: CompletedProcedurePayload,
    },
    CompleteProcedure {
        input: CompletedProcedurePayload,
    },
    RecordPerioExam {
        input: NewPerioExamPayload,
    },
    RecordPerioReadings {
        input: NewPerioExamPayload,
    },
    AddPerioReadings {
        exam_id: String,
        entries: Vec<PerioEntryPayload>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected_revision: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        resolve_conflict: Option<bool>,
    },
    RevisePerioExam {
        exam_id: String,
        entries: Vec<PerioEntryPayload>,
        reason: String,
    },
    StagePerioExam {
        exam_id: String,
        stage: u8,
        grade: PerioGradePayload,
    },
    FinishPerioExam {
        exam_id: String,
        acknowledge_incomplete: bool,
    },
    RecordBoneLoss {
        exam_id: String,
        bone_loss_pct: i64,
    },
    ReviseMissingReason {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        finding_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        procedure_id: Option<String>,
        missing_reason: MissingReason,
        reason: String,
    },
    CarryForwardPerioExam {
        input: CarriedPerioExamPayload,
    },
    Undo {
        undone_command_id: String,
        reason: String,
    },
    EnterInError {
        stream: ClinicalStreamPayload,
        reason: String,
    },
    ReviseProcedure {
        procedure_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        code: Option<String>,
        target: AnatomicalTargetPayload,
        reason: String,
    },
    SetShowPrimaryTeeth {
        show: bool,
    },
    UndoShowPrimaryTeeth {
        undone_command_id: String,
    },
    AddNoteRevision {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        note_id: Option<String>,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        appointment_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        teeth: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reason: Option<String>,
    },
    SignNote {
        note_id: String,
        revision_hash: String,
    },
    RecordHistory {
        kind: HistoryKindPayload,
        name: String,
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        source: Option<String>,
    },
    ReviseHistory {
        kind: HistoryKindPayload,
        id: String,
        name: String,
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        source: Option<String>,
        reason: String,
    },
    HistoryEnteredInError {
        kind: HistoryKindPayload,
        id: String,
        reason: String,
    },
    HistoryInactivated {
        kind: HistoryKindPayload,
        id: String,
        reason: String,
    },
    PremedTaken {},
    NoKnownAllergies {},
    ReviewHistory {
        lists: Vec<HistoryKindPayload>,
        #[serde(default)]
        patient_confirmed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        appointment_id: Option<String>,
    },
    AcknowledgeHistory {
        signer_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        signer_person_id: Option<String>,
        #[serde(
            default,
            with = "iso_date_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional, type = "string")]
        signed_on: Option<NaiveDate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        appointment_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        note: Option<String>,
    },
    AcceptPlanItem {
        plan_item_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected_fee_cents: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected_patient_cents: Option<i64>,
    },
    DeclinePlanItem {
        plan_item_id: String,
        #[serde(
            default,
            with = "iso_date_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional, type = "string")]
        follow_up_on: Option<NaiveDate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected_fee_cents: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected_patient_cents: Option<i64>,
    },
    SetPlanItemReferred {
        plan_item_id: String,
        referred: bool,
    },
    SetPlanPhaseTarget {
        phase: i64,
        #[serde(
            default,
            with = "iso_date_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional, type = "string")]
        target_on: Option<NaiveDate>,
    },
    LinkPlanAlternatives {
        item_ids: Vec<String>,
        longevity_notes: Vec<Option<String>>,
    },
    SendLabCase {
        plan_item_ids: Vec<String>,
        lab_id: String,
        provider_id: String,
        material: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        shade: Option<String>,
        #[serde(with = "iso_date")]
        #[ts(type = "string")]
        impression_on: NaiveDate,
        impression_method: ImpressionMethodPayload,
        #[serde(with = "iso_date")]
        #[ts(type = "string")]
        due_on: NaiveDate,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        appointment_id: Option<String>,
    },
    AdvanceLabCase {
        lab_case_id: String,
        stage: LabCaseAdvancePayload,
    },
    ReceiveLabCase {
        lab_case_id: String,
    },
    RecordLabInvoice {
        lab_case_id: String,
        amount_cents: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        invoice_number: Option<String>,
    },
    LinkLabCaseVisit {
        lab_case_id: String,
        #[serde(default)]
        appointment_id: Option<String>,
    },
    RegisterDocument {
        relative_path: String,
        kind: DocumentKindPayload,
        #[serde(default)]
        teeth: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        procedure_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        provider_id: Option<String>,
        #[serde(
            default,
            with = "iso_date_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional, type = "string")]
        acquired_on: Option<NaiveDate>,
    },
}
