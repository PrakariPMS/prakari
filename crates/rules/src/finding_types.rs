use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartState {
    Existing,
    Condition,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingScope {
    Surfaces,
    WholeTooth,
    Either,
    Arch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingType {
    ExistingRestoration,
    ExistingSealant,
    ExistingCrown,
    ExistingVeneer,
    ExistingRootCanal,
    ExistingPostCore,
    ExistingImplant,
    ExistingBridgeRetainer,
    ExistingPontic,
    ExistingOther,
    ExistingDentureFull,
    ExistingDenturePartial,
    Caries,
    DefectiveRestoration,
    Fracture,
    Impacted,
    Unerupted,
    PeriapicalLesion,
    ConditionOther,
    Missing,
    Present,
}

impl FindingType {
    pub const ALL: [FindingType; 21] = [
        FindingType::ExistingRestoration,
        FindingType::ExistingSealant,
        FindingType::ExistingCrown,
        FindingType::ExistingVeneer,
        FindingType::ExistingRootCanal,
        FindingType::ExistingPostCore,
        FindingType::ExistingImplant,
        FindingType::ExistingBridgeRetainer,
        FindingType::ExistingPontic,
        FindingType::ExistingOther,
        FindingType::ExistingDentureFull,
        FindingType::ExistingDenturePartial,
        FindingType::Caries,
        FindingType::DefectiveRestoration,
        FindingType::Fracture,
        FindingType::Impacted,
        FindingType::Unerupted,
        FindingType::PeriapicalLesion,
        FindingType::ConditionOther,
        FindingType::Missing,
        FindingType::Present,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FindingType::ExistingRestoration => "existing_restoration",
            FindingType::ExistingSealant => "existing_sealant",
            FindingType::ExistingCrown => "existing_crown",
            FindingType::ExistingVeneer => "existing_veneer",
            FindingType::ExistingRootCanal => "existing_root_canal",
            FindingType::ExistingPostCore => "existing_post_core",
            FindingType::ExistingImplant => "existing_implant",
            FindingType::ExistingBridgeRetainer => "existing_bridge_retainer",
            FindingType::ExistingPontic => "existing_pontic",
            FindingType::ExistingOther => "existing_other",
            FindingType::ExistingDentureFull => "existing_denture_full",
            FindingType::ExistingDenturePartial => "existing_denture_partial",
            FindingType::Caries => "caries",
            FindingType::DefectiveRestoration => "defective_restoration",
            FindingType::Fracture => "fracture",
            FindingType::Impacted => "impacted",
            FindingType::Unerupted => "unerupted",
            FindingType::PeriapicalLesion => "periapical_lesion",
            FindingType::ConditionOther => "condition_other",
            FindingType::Missing => "missing",
            FindingType::Present => "present",
        }
    }

    pub fn parse(text: &str) -> Option<FindingType> {
        FindingType::ALL
            .into_iter()
            .find(|finding_type| finding_type.as_str() == text)
    }

    pub fn chart_state(self) -> ChartState {
        match self {
            FindingType::ExistingRestoration
            | FindingType::ExistingSealant
            | FindingType::ExistingCrown
            | FindingType::ExistingVeneer
            | FindingType::ExistingRootCanal
            | FindingType::ExistingPostCore
            | FindingType::ExistingImplant
            | FindingType::ExistingBridgeRetainer
            | FindingType::ExistingPontic
            | FindingType::ExistingOther
            | FindingType::ExistingDentureFull
            | FindingType::ExistingDenturePartial
            | FindingType::Present => ChartState::Existing,
            FindingType::Caries
            | FindingType::DefectiveRestoration
            | FindingType::Fracture
            | FindingType::Impacted
            | FindingType::Unerupted
            | FindingType::PeriapicalLesion
            | FindingType::ConditionOther => ChartState::Condition,
            FindingType::Missing => ChartState::Missing,
        }
    }

    pub fn scope(self) -> FindingScope {
        match self {
            FindingType::ExistingRestoration
            | FindingType::ExistingSealant
            | FindingType::Caries
            | FindingType::DefectiveRestoration => FindingScope::Surfaces,
            FindingType::ExistingOther | FindingType::Fracture | FindingType::ConditionOther => {
                FindingScope::Either
            }
            FindingType::ExistingDentureFull | FindingType::ExistingDenturePartial => {
                FindingScope::Arch
            }
            FindingType::ExistingCrown
            | FindingType::ExistingVeneer
            | FindingType::ExistingRootCanal
            | FindingType::ExistingPostCore
            | FindingType::ExistingImplant
            | FindingType::ExistingBridgeRetainer
            | FindingType::ExistingPontic
            | FindingType::Impacted
            | FindingType::Unerupted
            | FindingType::PeriapicalLesion
            | FindingType::Missing
            | FindingType::Present => FindingScope::WholeTooth,
        }
    }

    pub fn takes_material(self) -> bool {
        matches!(
            self,
            FindingType::ExistingRestoration
                | FindingType::ExistingCrown
                | FindingType::ExistingVeneer
        )
    }

    pub fn requires_label(self) -> bool {
        matches!(
            self,
            FindingType::ExistingOther | FindingType::ConditionOther
        )
    }

    pub fn takes_missing_reason(self) -> bool {
        self == FindingType::Missing
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum Material {
    Amalgam,
    Composite,
    Gold,
    PorcelainCeramic,
    PorcelainFusedToMetal,
    GlassIonomer,
    Temporary,
    Unknown,
}

impl Material {
    pub const ALL: [Material; 8] = [
        Material::Amalgam,
        Material::Composite,
        Material::Gold,
        Material::PorcelainCeramic,
        Material::PorcelainFusedToMetal,
        Material::GlassIonomer,
        Material::Temporary,
        Material::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Material::Amalgam => "amalgam",
            Material::Composite => "composite",
            Material::Gold => "gold",
            Material::PorcelainCeramic => "porcelain_ceramic",
            Material::PorcelainFusedToMetal => "porcelain_fused_to_metal",
            Material::GlassIonomer => "glass_ionomer",
            Material::Temporary => "temporary",
            Material::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Option<Material> {
        Material::ALL
            .into_iter()
            .find(|material| material.as_str() == text)
    }

    pub fn takes_alloy(self) -> bool {
        matches!(self, Material::Gold | Material::PorcelainFusedToMetal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum AlloyGrade {
    HighNoble,
    Noble,
    Base,
}

impl AlloyGrade {
    pub const ALL: [AlloyGrade; 3] = [AlloyGrade::HighNoble, AlloyGrade::Noble, AlloyGrade::Base];

    pub fn as_str(self) -> &'static str {
        match self {
            AlloyGrade::HighNoble => "high_noble",
            AlloyGrade::Noble => "noble",
            AlloyGrade::Base => "base",
        }
    }

    pub fn parse(text: &str) -> Option<AlloyGrade> {
        AlloyGrade::ALL
            .into_iter()
            .find(|grade| grade.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
#[serde(rename_all = "snake_case")]
pub enum MissingReason {
    Extracted,
    Congenital,
    Exfoliated,
    Periodontal,
    Caries,
    Trauma,
    Unknown,
    Other,
}

impl MissingReason {
    pub fn as_str(self) -> &'static str {
        match self {
            MissingReason::Extracted => "extracted",
            MissingReason::Congenital => "congenital",
            MissingReason::Exfoliated => "exfoliated",
            MissingReason::Periodontal => "periodontal",
            MissingReason::Caries => "caries",
            MissingReason::Trauma => "trauma",
            MissingReason::Unknown => "unknown",
            MissingReason::Other => "other",
        }
    }

    pub fn parse(text: &str) -> Option<MissingReason> {
        [
            MissingReason::Extracted,
            MissingReason::Congenital,
            MissingReason::Exfoliated,
            MissingReason::Periodontal,
            MissingReason::Caries,
            MissingReason::Trauma,
            MissingReason::Unknown,
            MissingReason::Other,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == text)
    }
}
