use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PregnancyCategory {
    A,
    B,
    C,
    D,
    X,
}

impl PregnancyCategory {
    pub const ALL: [PregnancyCategory; 5] = [Self::A, Self::B, Self::C, Self::D, Self::X];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::X => "X",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        Self::ALL
            .into_iter()
            .find(|category| category.as_str().eq_ignore_ascii_case(trimmed))
    }

    pub const fn is_high_risk(self) -> bool {
        matches!(self, Self::D | Self::X)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum DeaSchedule {
    II,
    III,
    IV,
    V,
}

impl DeaSchedule {
    pub const ALL: [DeaSchedule; 4] = [Self::II, Self::III, Self::IV, Self::V];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::II => "II",
            Self::III => "III",
            Self::IV => "IV",
            Self::V => "V",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        Self::ALL
            .into_iter()
            .find(|schedule| schedule.as_str().eq_ignore_ascii_case(trimmed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllergyRecord<'a> {
    pub allergen: &'a str,
    pub reaction: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllergyAlert {
    pub allergen: String,
    pub reaction: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PregnancyWarning {
    pub category: PregnancyCategory,
    pub message: String,
}

struct CrossReactivityClass {
    triggers: &'static [&'static str],
    drugs: &'static [&'static str],
}

const CROSS_REACTIVITY_CLASSES: &[CrossReactivityClass] = &[
    CrossReactivityClass {
        triggers: &[
            "penicillin",
            "beta-lactam",
            "beta lactam",
            "amoxicillin",
            "ampicillin",
            "augmentin",
            "cephalexin",
            "keflex",
            "cefadroxil",
            "cephalosporin",
        ],
        drugs: &[
            "amoxicillin",
            "amoxicillin-clavulanate",
            "augmentin",
            "ampicillin",
            "penicillin",
            "penicillin vk",
            "cephalexin",
            "keflex",
            "cefadroxil",
        ],
    },
    CrossReactivityClass {
        triggers: &[
            "nsaid",
            "aspirin",
            "ibuprofen",
            "naproxen",
            "ketorolac",
            "celecoxib",
        ],
        drugs: &["ibuprofen", "naproxen", "aspirin", "ketorolac", "celecoxib"],
    },
    CrossReactivityClass {
        triggers: &["sulfa", "sulfonamide", "sulfamethoxazole", "bactrim"],
        drugs: &[
            "sulfamethoxazole",
            "trimethoprim-sulfamethoxazole",
            "bactrim",
        ],
    },
    CrossReactivityClass {
        triggers: &[
            "macrolide",
            "erythromycin",
            "azithromycin",
            "clarithromycin",
        ],
        drugs: &["azithromycin", "clarithromycin", "erythromycin"],
    },
    CrossReactivityClass {
        triggers: &["opioid", "codeine", "hydrocodone", "oxycodone", "tramadol"],
        drugs: &[
            "codeine",
            "hydrocodone",
            "oxycodone",
            "tramadol",
            "acetaminophen-codeine",
        ],
    },
    CrossReactivityClass {
        triggers: &[
            "amide",
            "lidocaine",
            "articaine",
            "mepivacaine",
            "bupivacaine",
        ],
        drugs: &["lidocaine", "articaine", "mepivacaine", "bupivacaine"],
    },
];

const TETRACYCLINES: &[&str] = &["doxycycline", "tetracycline", "minocycline"];
const BENZODIAZEPINES: &[&str] = &["diazepam", "alprazolam", "lorazepam"];
const NSAIDS: &[&str] = &["ibuprofen", "naproxen", "aspirin", "ketorolac"];
const CATEGORY_X_DRUGS: &[&str] = &["triazolam"];
const CATEGORY_B_DRUGS: &[&str] = &[
    "amoxicillin",
    "penicillin",
    "penicillin vk",
    "acetaminophen",
    "azithromycin",
    "chlorhexidine",
    "cephalexin",
    "lidocaine",
];

const SCHEDULE_II_DRUGS: &[&str] = &["hydrocodone", "oxycodone"];
const SCHEDULE_III_DRUGS: &[&str] = &["acetaminophen-codeine", "codeine"];
const SCHEDULE_IV_DRUGS: &[&str] = &[
    "tramadol",
    "alprazolam",
    "diazepam",
    "triazolam",
    "lorazepam",
];

const TETRACYCLINE_WARNING: &str = "Category D — risk of permanent fetal tooth discoloration and enamel hypoplasia; contraindicated in pregnancy.";
const BENZODIAZEPINE_WARNING: &str = "Category D — benzodiazepine risk of fetal anomalies and neonatal withdrawal; avoid in pregnancy.";
const NSAID_WARNING: &str = "Category D (after 20 weeks) — NSAID risk of premature closure of fetal ductus arteriosus and oligohydramnios.";
const TRIAZOLAM_WARNING: &str = "Category X — contraindicated in pregnancy.";
const GENERIC_CATEGORY_D_WARNING: &str = "Category D — positive evidence of human fetal risk; use in pregnancy only if benefits clearly outweigh risks.";
const GENERIC_CATEGORY_X_WARNING: &str =
    "Category X — contraindicated in pregnancy; fetal risks clearly outweigh any possible benefit.";

fn normalized(text: &str) -> String {
    text.trim().to_ascii_lowercase()
}

fn contains_term(haystack: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| haystack.contains(term))
}

fn direct_match(drug: &str, allergen: &str) -> bool {
    !drug.is_empty() && !allergen.is_empty() && (drug.contains(allergen) || allergen.contains(drug))
}

fn cross_reacts(drug: &str, allergen: &str) -> bool {
    CROSS_REACTIVITY_CLASSES
        .iter()
        .any(|class| contains_term(allergen, class.triggers) && contains_term(drug, class.drugs))
}

fn format_allergy_message(
    allergen: &str,
    reaction: Option<&str>,
    drug_name: &str,
    by_class: bool,
) -> String {
    let reaction_label = reaction
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("reaction not recorded");
    if by_class {
        format!("{allergen} allergy ({reaction_label}): {drug_name} cross-reacts with {allergen}.")
    } else {
        format!(
            "{allergen} allergy ({reaction_label}): {drug_name} matches documented {allergen} allergy."
        )
    }
}

pub fn matching_allergy_alerts(
    drug_name: &str,
    allergies: &[AllergyRecord<'_>],
) -> Vec<AllergyAlert> {
    let drug_clean = drug_name.trim();
    let drug_norm = normalized(drug_clean);
    if drug_norm.is_empty() {
        return Vec::new();
    }
    let mut alerts = Vec::new();
    for allergy in allergies {
        let allergen_clean = allergy.allergen.trim();
        let allergen_norm = normalized(allergen_clean);
        if allergen_norm.is_empty() {
            continue;
        }
        let is_direct = direct_match(&drug_norm, &allergen_norm);
        let is_class = !is_direct && cross_reacts(&drug_norm, &allergen_norm);
        if is_direct || is_class {
            let reaction = allergy
                .reaction
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(ToString::to_string);
            let message =
                format_allergy_message(allergen_clean, reaction.as_deref(), drug_clean, is_class);
            alerts.push(AllergyAlert {
                allergen: allergen_clean.to_string(),
                reaction,
                message,
            });
        }
    }
    alerts
}

fn drug_pregnancy_profile(drug_norm: &str) -> Option<(PregnancyCategory, Option<&'static str>)> {
    if contains_term(drug_norm, CATEGORY_X_DRUGS) {
        return Some((PregnancyCategory::X, Some(TRIAZOLAM_WARNING)));
    }
    if contains_term(drug_norm, TETRACYCLINES) {
        return Some((PregnancyCategory::D, Some(TETRACYCLINE_WARNING)));
    }
    if contains_term(drug_norm, BENZODIAZEPINES) {
        return Some((PregnancyCategory::D, Some(BENZODIAZEPINE_WARNING)));
    }
    if contains_term(drug_norm, NSAIDS) {
        return Some((PregnancyCategory::D, Some(NSAID_WARNING)));
    }
    if contains_term(drug_norm, CATEGORY_B_DRUGS) {
        return Some((PregnancyCategory::B, None));
    }
    None
}

pub fn evaluate_pregnancy_risk(
    drug_name: &str,
    explicit_category: Option<PregnancyCategory>,
    is_pregnant: bool,
) -> (Option<PregnancyCategory>, Option<PregnancyWarning>) {
    let drug_norm = normalized(drug_name);
    let derived = if drug_norm.is_empty() {
        None
    } else {
        drug_pregnancy_profile(&drug_norm)
    };
    let category = explicit_category.or_else(|| derived.map(|(cat, _)| cat));
    let warning = if is_pregnant {
        match category {
            Some(PregnancyCategory::D) => {
                let message = match derived {
                    Some((PregnancyCategory::D, Some(text))) => text,
                    _ => GENERIC_CATEGORY_D_WARNING,
                };
                Some(PregnancyWarning {
                    category: PregnancyCategory::D,
                    message: message.to_string(),
                })
            }
            Some(PregnancyCategory::X) => {
                let message = match derived {
                    Some((PregnancyCategory::X, Some(text))) => text,
                    _ => GENERIC_CATEGORY_X_WARNING,
                };
                Some(PregnancyWarning {
                    category: PregnancyCategory::X,
                    message: message.to_string(),
                })
            }
            _ => None,
        }
    } else {
        None
    };
    (category, warning)
}

pub fn effective_dea_schedule(
    drug_name: &str,
    explicit_schedule: Option<DeaSchedule>,
) -> Option<DeaSchedule> {
    if explicit_schedule.is_some() {
        return explicit_schedule;
    }
    let drug_norm = normalized(drug_name);
    if drug_norm.is_empty() {
        return None;
    }
    if contains_term(&drug_norm, SCHEDULE_II_DRUGS) {
        return Some(DeaSchedule::II);
    }
    if contains_term(&drug_norm, SCHEDULE_III_DRUGS) {
        return Some(DeaSchedule::III);
    }
    if contains_term(&drug_norm, SCHEDULE_IV_DRUGS) {
        return Some(DeaSchedule::IV);
    }
    None
}
