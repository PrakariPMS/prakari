use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::types::Type;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use ts_rs::TS;

use crate::chart_events::{self, StreamType};
use crate::clinical::finding_lifecycle::{
    self, ENTERED_IN_ERROR_STATUS as FINDING_ENTERED_IN_ERROR, FindingContext, FindingEvent,
    FindingState,
};
use crate::clinical::procedure_lifecycle::{
    self, COMPLETED_STATUS, ENTERED_IN_ERROR_EVENT,
    ENTERED_IN_ERROR_STATUS as PROCEDURE_ENTERED_IN_ERROR, ProcedureContext, ProcedureEvent,
    ProcedureState,
};
use crate::clinical::{AnatomicalTargetInput, ClinicalError, TargetProjection, owned_targets};
use crate::clinical_corrections;
use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::finding_types::{AlloyGrade, FindingType, Material, MissingReason};
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::procedure_codes::{self, HistoryKind};

const CHART_STATE: &str = "chart_state";
const CHART_ENTRIES: &str = "chart_entries";
const CHART_STOPS: &str = "chart_stops";
const FINDING_BEFORE_PROCEDURE: u8 = 0;
const PROCEDURE_AFTER_FINDING: u8 = 1;
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const SET_SHOW_PRIMARY_TEETH: &str = "set_show_primary_teeth";
const UNDO_SHOW_PRIMARY_TEETH: &str = "undo_show_primary_teeth";
const CHART_TABLE: &str = "chart";
const PROCEDURE_OWNER_COLUMN: &str = "procedure_id";
const FINDING_OWNER_COLUMN: &str = "finding_id";
const PLAN_ITEM_OWNER_COLUMN: &str = "plan_item_id";
const UNIVERSAL_NUMBERING: &str = "universal";
const ARCH_REGION_KIND: &str = "arch";
const QUADRANT_REGION_KIND: &str = "quadrant";
const SEXTANT_REGION_KIND: &str = "sextant";
const WHOLE_MOUTH_REGION_KIND: &str = "whole_mouth";
const SUPERNUMERARY_SUFFIX: &str = "S";
const SUPERNUMERARY_NUMBER_OFFSET: u32 = 50;
const UPPER_ARCH: &str = "upper";
const LOWER_ARCH: &str = "lower";
const MONTHS_PER_YEAR: i64 = 12;
const SURFACE_SLOTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryId {
    Finding(String),
    Procedure(String),
    PlanItem(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "LegendPayload")]
pub enum Legend {
    Existing,
    Completed,
    Condition,
    Planned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "LayerKindPayload")]
pub enum LayerKind {
    Restoration,
    Sealant,
    Crown,
    Veneer,
    RootCanal,
    PostCore,
    BridgeRetainer,
    Pontic,
    Implant,
    Extraction,
    Caries,
    DefectiveRestoration,
    Fracture,
    PeriapicalLesion,
    ExistingOther,
    ConditionOther,
    DentureFull,
    DenturePartial,
    RegionWork,
}

impl LayerKind {
    fn covers_whole_tooth(self) -> bool {
        matches!(self, LayerKind::Crown | LayerKind::BridgeRetainer)
    }

    fn clears_in_its_slot(self, earlier: LayerKind) -> bool {
        earlier == self
            || (self == LayerKind::Restoration
                && matches!(
                    earlier,
                    LayerKind::Caries | LayerKind::DefectiveRestoration | LayerKind::Sealant
                ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerSubject {
    ProcedureCode { code: String, description: String },
    FindingType(FindingType),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub kind: LayerKind,
    pub legend: Legend,
    pub material: Option<Material>,
    pub alloy: Option<AlloyGrade>,
    pub label: Option<String>,
    pub source: EntryId,
    pub visit: Option<i64>,
    pub subject: Option<LayerSubject>,
    pub referred: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Erupted,
    Unerupted { impacted: bool },
    Missing { reason: Option<MissingReason> },
    Implant,
    Pontic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    Mesial,
    OcclusalIncisal,
    Distal,
    BuccalFacial,
    Lingual,
}

impl Surface {
    pub const ALL: [Surface; SURFACE_SLOTS] = [
        Surface::Mesial,
        Surface::OcclusalIncisal,
        Surface::Distal,
        Surface::BuccalFacial,
        Surface::Lingual,
    ];

    fn parse(letter: char) -> Option<Surface> {
        match letter {
            'M' => Some(Surface::Mesial),
            'O' | 'I' => Some(Surface::OcclusalIncisal),
            'D' => Some(Surface::Distal),
            'B' | 'F' => Some(Surface::BuccalFacial),
            'L' => Some(Surface::Lingual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToothState {
    pub tooth: String,
    pub parent: Option<String>,
    pub presence: Presence,
    pub presence_set_by: Option<EntryId>,
    pub layers: Vec<Layer>,
    pub surfaces: [Vec<Layer>; SURFACE_SLOTS],
}

impl ToothState {
    pub fn surface(&self, surface: Surface) -> &[Layer] {
        &self.surfaces[surface as usize]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplaced {
    pub source: EntryId,
    pub target: TargetProjection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionState {
    pub region_kind: String,
    pub region: Option<String>,
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryDate {
    pub kind: HistoryKind,
    pub service_date: NaiveDate,
    pub code: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartState {
    pub as_of: NaiveDate,
    pub teeth: Vec<ToothState>,
    pub upper_arch: Vec<Layer>,
    pub lower_arch: Vec<Layer>,
    pub regions: Vec<RegionState>,
    pub unplaced: Vec<Unplaced>,
    pub show_primary_teeth: bool,
    pub birth_date: Option<NaiveDate>,
    pub history_dates: Vec<HistoryDate>,
}

impl ChartState {
    pub fn tooth(&self, designation: &str) -> Option<&ToothState> {
        self.teeth.iter().find(|tooth| tooth.tooth == designation)
    }

    pub fn region(&self, region_kind: &str, region: Option<&str>) -> Option<&RegionState> {
        self.regions
            .iter()
            .find(|state| state.region_kind == region_kind && state.region.as_deref() == region)
    }
}

struct ToothTiming {
    tooth: &'static str,
    erupts_at_months: i64,
    exfoliates_at_months: Option<i64>,
}

const fn permanent(tooth: &'static str, erupts_at_years: i64) -> ToothTiming {
    ToothTiming {
        tooth,
        erupts_at_months: erupts_at_years * MONTHS_PER_YEAR,
        exfoliates_at_months: None,
    }
}

const fn primary(
    tooth: &'static str,
    erupts_at_months: i64,
    exfoliates_at_years: i64,
) -> ToothTiming {
    ToothTiming {
        tooth,
        erupts_at_months,
        exfoliates_at_months: Some(exfoliates_at_years * MONTHS_PER_YEAR),
    }
}

const ERUPTION_TABLE_PENDING_DENTIST_REVIEW: [ToothTiming; 52] = [
    permanent("1", 17),
    permanent("2", 12),
    permanent("3", 6),
    permanent("4", 10),
    permanent("5", 10),
    permanent("6", 11),
    permanent("7", 8),
    permanent("8", 7),
    permanent("9", 7),
    permanent("10", 8),
    permanent("11", 11),
    permanent("12", 10),
    permanent("13", 10),
    permanent("14", 6),
    permanent("15", 12),
    permanent("16", 17),
    permanent("17", 17),
    permanent("18", 11),
    permanent("19", 6),
    permanent("20", 11),
    permanent("21", 10),
    permanent("22", 9),
    permanent("23", 7),
    permanent("24", 6),
    permanent("25", 6),
    permanent("26", 7),
    permanent("27", 9),
    permanent("28", 10),
    permanent("29", 11),
    permanent("30", 6),
    permanent("31", 11),
    permanent("32", 17),
    primary("A", 25, 12),
    primary("B", 13, 11),
    primary("C", 16, 12),
    primary("D", 9, 8),
    primary("E", 8, 7),
    primary("F", 8, 7),
    primary("G", 9, 8),
    primary("H", 16, 12),
    primary("I", 13, 11),
    primary("J", 25, 12),
    primary("K", 23, 12),
    primary("L", 14, 11),
    primary("M", 17, 12),
    primary("N", 10, 8),
    primary("O", 6, 7),
    primary("P", 6, 7),
    primary("Q", 10, 8),
    primary("R", 17, 12),
    primary("S", 14, 11),
    primary("T", 23, 12),
];

impl ToothTiming {
    fn default_presence(&self, age_in_months: Option<i64>) -> Presence {
        let reached = |months: i64| age_in_months.is_none_or(|age| age >= months);
        if self.exfoliates_at_months.is_some_and(reached) {
            Presence::Missing {
                reason: Some(MissingReason::Exfoliated),
            }
        } else if reached(self.erupts_at_months) {
            Presence::Erupted
        } else {
            Presence::Unerupted { impacted: false }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum ChartEffect {
    Restoration,
    Sealant,
    Crown,
    Veneer,
    RootCanal,
    PostCore,
    BridgeRetainer,
    Pontic,
    Implant,
    Extraction,
}

impl ChartEffect {
    fn parse(text: &str) -> Option<ChartEffect> {
        match text {
            "restoration" => Some(ChartEffect::Restoration),
            "sealant" => Some(ChartEffect::Sealant),
            "crown" => Some(ChartEffect::Crown),
            "veneer" => Some(ChartEffect::Veneer),
            "root_canal" => Some(ChartEffect::RootCanal),
            "post_core" => Some(ChartEffect::PostCore),
            "bridge_retainer" => Some(ChartEffect::BridgeRetainer),
            "pontic" => Some(ChartEffect::Pontic),
            "implant" => Some(ChartEffect::Implant),
            "extraction" => Some(ChartEffect::Extraction),
            _ => None,
        }
    }

    fn layer_kind(self) -> LayerKind {
        match self {
            ChartEffect::Restoration => LayerKind::Restoration,
            ChartEffect::Sealant => LayerKind::Sealant,
            ChartEffect::Crown => LayerKind::Crown,
            ChartEffect::Veneer => LayerKind::Veneer,
            ChartEffect::RootCanal => LayerKind::RootCanal,
            ChartEffect::PostCore => LayerKind::PostCore,
            ChartEffect::BridgeRetainer => LayerKind::BridgeRetainer,
            ChartEffect::Pontic => LayerKind::Pontic,
            ChartEffect::Implant => LayerKind::Implant,
            ChartEffect::Extraction => LayerKind::Extraction,
        }
    }

    fn mark(self, legend: Legend, stated_cause: Option<MissingReason>) -> Mark {
        match self {
            ChartEffect::Pontic => Mark::Pontic(legend),
            ChartEffect::Implant => Mark::Presence(Presence::Implant),
            ChartEffect::Extraction => Mark::Presence(Presence::Missing {
                reason: Some(stated_cause.unwrap_or(MissingReason::Extracted)),
            }),
            painted => Mark::Tooth(painted.layer_kind(), legend),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Mark {
    Presence(Presence),
    Pontic(Legend),
    Present,
    Tooth(LayerKind, Legend),
    Arch(LayerKind, Legend),
}

fn finding_mark(finding_type: FindingType, missing_reason: Option<MissingReason>) -> Mark {
    let existing = |kind| Mark::Tooth(kind, Legend::Existing);
    let condition = |kind| Mark::Tooth(kind, Legend::Condition);
    match finding_type {
        FindingType::ExistingRestoration => existing(LayerKind::Restoration),
        FindingType::ExistingSealant => existing(LayerKind::Sealant),
        FindingType::ExistingCrown => existing(LayerKind::Crown),
        FindingType::ExistingVeneer => existing(LayerKind::Veneer),
        FindingType::ExistingRootCanal => existing(LayerKind::RootCanal),
        FindingType::ExistingPostCore => existing(LayerKind::PostCore),
        FindingType::ExistingBridgeRetainer => existing(LayerKind::BridgeRetainer),
        FindingType::ExistingOther => existing(LayerKind::ExistingOther),
        FindingType::ExistingImplant => Mark::Presence(Presence::Implant),
        FindingType::ExistingPontic => Mark::Pontic(Legend::Existing),
        FindingType::ExistingDentureFull => Mark::Arch(LayerKind::DentureFull, Legend::Existing),
        FindingType::ExistingDenturePartial => {
            Mark::Arch(LayerKind::DenturePartial, Legend::Existing)
        }
        FindingType::Caries => condition(LayerKind::Caries),
        FindingType::DefectiveRestoration => condition(LayerKind::DefectiveRestoration),
        FindingType::Fracture => condition(LayerKind::Fracture),
        FindingType::PeriapicalLesion => condition(LayerKind::PeriapicalLesion),
        FindingType::ConditionOther => condition(LayerKind::ConditionOther),
        FindingType::Impacted => Mark::Presence(Presence::Unerupted { impacted: true }),
        FindingType::Unerupted => Mark::Presence(Presence::Unerupted { impacted: false }),
        FindingType::Missing => Mark::Presence(Presence::Missing {
            reason: missing_reason,
        }),
        FindingType::Present => Mark::Present,
    }
}

fn finding_legend(finding_type: FindingType) -> Legend {
    match finding_mark(finding_type, None) {
        Mark::Tooth(_, legend) | Mark::Arch(_, legend) | Mark::Pontic(legend) => legend,
        Mark::Presence(_) | Mark::Present => match finding_type {
            FindingType::ExistingImplant => Legend::Existing,
            _ => Legend::Condition,
        },
    }
}

impl Mark {
    fn is_presence_mark(self) -> bool {
        matches!(self, Mark::Presence(_) | Mark::Pontic(_) | Mark::Present)
    }
}

struct ChartEntry {
    source: EntryId,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
    label: Option<String>,
    visit: Option<i64>,
    subject: LayerSubject,
    legend: Legend,
    referred: bool,
    targets: Vec<TargetProjection>,
}

impl ChartEntry {
    fn layer(&self, kind: LayerKind, legend: Legend) -> Layer {
        Layer {
            kind,
            legend,
            material: self.material,
            alloy: self.alloy,
            label: self.label.clone(),
            source: self.source.clone(),
            visit: self.visit,
            subject: None,
            referred: self.referred,
        }
    }

    fn region_layer(&self) -> Layer {
        Layer {
            subject: Some(self.subject.clone()),
            ..self.layer(LayerKind::RegionWork, self.legend)
        }
    }

    fn unplaced(&self, target: &TargetProjection) -> Unplaced {
        Unplaced {
            source: self.source.clone(),
            target: target.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntryRank {
    Finding,
    Procedure,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct EntryOrder {
    date: NaiveDate,
    rank: EntryRank,
    position: i64,
}

struct RecordedEntry {
    id: String,
    order: EntryOrder,
    mark: Option<Mark>,
    entry: ChartEntry,
}

struct PlannedEntry {
    effect: Option<ChartEffect>,
    open: bool,
    entry: ChartEntry,
}

struct PlanDrawing {
    applied: Vec<PlannedEntry>,
    faded: Vec<PlannedEntry>,
}

impl PlannedEntry {
    fn visit(&self) -> i64 {
        self.entry.visit.unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy)]
enum Arch {
    Upper,
    Lower,
}

struct ToothPlace {
    slot: usize,
    surfaces: Vec<Surface>,
}

const TOOTH_COUNT: usize = ERUPTION_TABLE_PENDING_DENTIST_REVIEW.len();

fn supernumerary_designation(parent: &str) -> String {
    match parent.parse::<u32>() {
        Ok(number) => (number + SUPERNUMERARY_NUMBER_OFFSET).to_string(),
        Err(_) => format!("{parent}{SUPERNUMERARY_SUFFIX}"),
    }
}

fn tooth_slot(target: &AnatomicalTargetInput) -> Option<usize> {
    if target.numbering_system != Some(UNIVERSAL_NUMBERING) {
        return None;
    }
    let designation = target.tooth?;
    ERUPTION_TABLE_PENDING_DENTIST_REVIEW
        .iter()
        .position(|timing| timing.tooth == designation)
        .or_else(|| {
            ERUPTION_TABLE_PENDING_DENTIST_REVIEW
                .iter()
                .position(|timing| supernumerary_designation(timing.tooth) == designation)
                .map(|index| index + TOOTH_COUNT)
        })
}

fn tooth_identity(slot: usize) -> (String, Option<String>) {
    let timing = &ERUPTION_TABLE_PENDING_DENTIST_REVIEW[slot % TOOTH_COUNT];
    if slot < TOOTH_COUNT {
        (timing.tooth.to_string(), None)
    } else {
        (
            supernumerary_designation(timing.tooth),
            Some(timing.tooth.to_string()),
        )
    }
}

fn default_presence(slot: usize, age_in_months: Option<i64>) -> Presence {
    ERUPTION_TABLE_PENDING_DENTIST_REVIEW
        .get(slot)
        .map_or(Presence::Erupted, |timing| {
            timing.default_presence(age_in_months)
        })
}

fn tooth_place(target: &AnatomicalTargetInput) -> Option<ToothPlace> {
    let slot = tooth_slot(target)?;
    let mut surfaces = target
        .surfaces
        .unwrap_or_default()
        .chars()
        .map(Surface::parse)
        .collect::<Option<Vec<_>>>()?;
    surfaces.sort();
    surfaces.dedup();
    Some(ToothPlace { slot, surfaces })
}

enum RegionSite<'a> {
    Arch(Arch),
    Other {
        kind: &'a str,
        region: Option<&'a str>,
    },
}

fn region_site<'a>(target: &AnatomicalTargetInput<'a>) -> Option<RegionSite<'a>> {
    if target.tooth.is_some() {
        return None;
    }
    match (target.region_kind?, target.region) {
        (ARCH_REGION_KIND, Some(UPPER_ARCH)) => Some(RegionSite::Arch(Arch::Upper)),
        (ARCH_REGION_KIND, Some(LOWER_ARCH)) => Some(RegionSite::Arch(Arch::Lower)),
        (kind @ (QUADRANT_REGION_KIND | SEXTANT_REGION_KIND), Some(region)) => {
            Some(RegionSite::Other {
                kind,
                region: Some(region),
            })
        }
        (kind @ WHOLE_MOUTH_REGION_KIND, None) => Some(RegionSite::Other { kind, region: None }),
        _ => None,
    }
}

#[derive(Default)]
struct ToothBuilder {
    targeted: bool,
    presence: Option<(Presence, EntryId)>,
    layers: Vec<Layer>,
    surfaces: [Vec<Layer>; SURFACE_SLOTS],
}

impl ToothBuilder {
    fn slots(&mut self, surfaces: &[Surface]) -> Vec<&mut Vec<Layer>> {
        if surfaces.is_empty() {
            return vec![&mut self.layers];
        }
        self.surfaces
            .iter_mut()
            .zip(Surface::ALL)
            .filter(|(_, surface)| surfaces.contains(surface))
            .map(|(slot, _)| slot)
            .collect()
    }

    fn clear_layers(&mut self) {
        self.layers.clear();
        self.surfaces.iter_mut().for_each(Vec::clear);
    }

    fn mark_presence(&mut self, presence: Presence, source: EntryId) {
        self.targeted = true;
        self.presence = Some((presence, source));
        self.clear_layers();
    }

    fn mark_present(&mut self, source: EntryId) {
        self.targeted = true;
        self.presence = Some((Presence::Erupted, source));
    }

    fn hide_layers_while_missing(&mut self, default: Presence) {
        let presence = self
            .presence
            .as_ref()
            .map_or(default, |(presence, _)| *presence);
        if matches!(presence, Presence::Missing { .. }) {
            self.clear_layers();
        }
    }

    fn paint(&mut self, layer: Layer, surfaces: &[Surface]) {
        self.targeted = true;
        if layer.kind.covers_whole_tooth() {
            self.surfaces.iter_mut().for_each(Vec::clear);
            self.layers
                .retain(|earlier| earlier.kind != LayerKind::Veneer);
        }
        for slot in self.slots(surfaces) {
            slot.retain(|earlier| !layer.kind.clears_in_its_slot(earlier.kind));
            slot.push(layer.clone());
        }
    }

    fn overlay(&mut self, layer: Layer, surfaces: &[Surface]) {
        self.targeted = true;
        for slot in self.slots(surfaces) {
            slot.push(layer.clone());
        }
    }

    fn finish(self, slot: usize, age_in_months: Option<i64>) -> ToothState {
        let (presence, presence_set_by) = match self.presence {
            Some((presence, source)) => (presence, Some(source)),
            None => (default_presence(slot, age_in_months), None),
        };
        let (tooth, parent) = tooth_identity(slot);
        ToothState {
            tooth,
            parent,
            presence,
            presence_set_by,
            layers: in_paint_order(self.layers),
            surfaces: self.surfaces.map(in_paint_order),
        }
    }
}

fn in_paint_order(mut layers: Vec<Layer>) -> Vec<Layer> {
    layers.sort_by_key(|layer| layer.legend);
    layers
}

struct ChartBuilder {
    teeth: Vec<ToothBuilder>,
    upper_arch: Vec<Layer>,
    lower_arch: Vec<Layer>,
    regions: Vec<RegionState>,
    unplaced: Vec<Unplaced>,
}

impl ChartBuilder {
    fn new() -> ChartBuilder {
        ChartBuilder {
            teeth: (0..2 * TOOTH_COUNT)
                .map(|_| ToothBuilder::default())
                .collect(),
            upper_arch: Vec::new(),
            lower_arch: Vec::new(),
            regions: Vec::new(),
            unplaced: Vec::new(),
        }
    }

    fn arch(&mut self, arch: Arch) -> &mut Vec<Layer> {
        match arch {
            Arch::Upper => &mut self.upper_arch,
            Arch::Lower => &mut self.lower_arch,
        }
    }

    fn region_layers(&mut self, site: &RegionSite) -> &mut Vec<Layer> {
        match site {
            RegionSite::Arch(arch) => self.arch(*arch),
            RegionSite::Other { kind, region } => {
                let position = self.regions.iter().position(|state| {
                    state.region_kind == *kind && state.region.as_deref() == *region
                });
                let index = position.unwrap_or_else(|| {
                    self.regions.push(RegionState {
                        region_kind: kind.to_string(),
                        region: region.map(str::to_string),
                        layers: Vec::new(),
                    });
                    self.regions.len() - 1
                });
                &mut self.regions[index].layers
            }
        }
    }

    fn paint_region(&mut self, site: &RegionSite, layer: Layer) {
        let layers = self.region_layers(site);
        layers.retain(|earlier| earlier.subject != layer.subject);
        layers.push(layer);
    }

    fn record(&mut self, mark: Option<Mark>, entry: &ChartEntry) {
        for target in &entry.targets {
            let place = target.place();
            match (region_site(&place), mark) {
                (Some(RegionSite::Arch(arch)), Some(Mark::Arch(kind, legend))) => {
                    let layers = self.arch(arch);
                    layers.retain(|earlier| earlier.kind != kind);
                    layers.push(entry.layer(kind, legend));
                }
                (Some(site), _) => self.paint_region(&site, entry.region_layer()),
                (None, Some(mark)) => self.record_on_tooth(mark, entry, target),
                (None, None) => {}
            }
        }
    }

    fn record_on_tooth(&mut self, mark: Mark, entry: &ChartEntry, target: &TargetProjection) {
        let Some(tooth) = tooth_place(&target.place()) else {
            self.unplaced.push(entry.unplaced(target));
            return;
        };
        let builder = &mut self.teeth[tooth.slot];
        match mark {
            Mark::Arch(..) => self.unplaced.push(entry.unplaced(target)),
            Mark::Presence(presence) => builder.mark_presence(presence, entry.source.clone()),
            Mark::Pontic(legend) => {
                builder.mark_presence(Presence::Pontic, entry.source.clone());
                builder.paint(entry.layer(LayerKind::Pontic, legend), &[]);
            }
            Mark::Present => builder.mark_present(entry.source.clone()),
            Mark::Tooth(kind, legend) => {
                builder.paint(entry.layer(kind, legend), &tooth.surfaces);
            }
        }
    }

    fn hide_layers_on_missing_teeth(&mut self, birth_date: Option<NaiveDate>, as_of: NaiveDate) {
        let age_in_months = birth_date.map(|birth_date| months_between(birth_date, as_of));
        for (slot, tooth) in self.teeth.iter_mut().enumerate() {
            tooth.hide_layers_while_missing(default_presence(slot, age_in_months));
        }
    }

    fn overlay(&mut self, planned: &PlannedEntry) {
        let entry = &planned.entry;
        for target in &entry.targets {
            let place = target.place();
            match (region_site(&place), planned.effect) {
                (Some(site), _) => self.region_layers(&site).push(entry.region_layer()),
                (None, Some(effect)) => match tooth_place(&place) {
                    Some(tooth) => self.teeth[tooth.slot].overlay(
                        entry.layer(effect.layer_kind(), Legend::Planned),
                        &tooth.surfaces,
                    ),
                    None => self.unplaced.push(entry.unplaced(target)),
                },
                (None, None) => {}
            }
        }
    }

    fn finish(self, as_of: NaiveDate, birth_date: Option<NaiveDate>) -> ChartState {
        let age_in_months = birth_date.map(|birth_date| months_between(birth_date, as_of));
        ChartState {
            as_of,
            teeth: self
                .teeth
                .into_iter()
                .enumerate()
                .filter(|(slot, tooth)| *slot < TOOTH_COUNT || tooth.targeted)
                .map(|(slot, tooth)| tooth.finish(slot, age_in_months))
                .collect(),
            upper_arch: in_paint_order(self.upper_arch),
            lower_arch: in_paint_order(self.lower_arch),
            regions: self
                .regions
                .into_iter()
                .map(|state| RegionState {
                    layers: in_paint_order(state.layers),
                    ..state
                })
                .collect(),
            unplaced: self.unplaced,
            show_primary_teeth: false,
            birth_date,
            history_dates: Vec::new(),
        }
    }
}

fn months_between(birth_date: NaiveDate, as_of: NaiveDate) -> i64 {
    let months = i64::from(as_of.year() - birth_date.year()) * MONTHS_PER_YEAR
        + i64::from(as_of.month())
        - i64::from(birth_date.month());
    if as_of.day() < birth_date.day() {
        months - 1
    } else {
        months
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanView {
    Current,
    Visit(i64),
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedPlan<'a> {
    pub version_id: &'a str,
    pub view: PlanView,
}

pub fn chart_state(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    as_of: NaiveDate,
    selected_plan: Option<SelectedPlan>,
) -> Result<ChartState, CommandError> {
    commands::read(
        db,
        reader,
        CHART_STATE,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| computed_chart_state(db, chart_id, as_of, selected_plan),
    )
}

pub fn chart_state_on_building_day(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    selected_plan: Option<SelectedPlan>,
) -> Result<ChartState, CommandError> {
    commands::read(
        db,
        reader,
        CHART_STATE,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| {
            let as_of = chart_building_today(db, chart_id)?;
            computed_chart_state(db, chart_id, as_of, selected_plan)
        },
    )
}

pub fn set_show_primary_teeth(
    db: &Db,
    request: &commands::CommandRequest,
    chart_id: &str,
    show: bool,
) -> Result<String, CommandError> {
    let patient_id = crate::clinical::patient_of_chart(db, chart_id)?;
    commands::run_refusable(
        db,
        SET_SHOW_PRIMARY_TEETH,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, ClinicalError> {
            let owner = crate::clinical::writable_chart(db, chart_id)?;
            let previous = chart_shows_primary_teeth(db, chart_id)?;
            write_show_primary_teeth(db, chart_id, show, previous)?;
            commands::audit_success(
                db,
                request,
                SET_SHOW_PRIMARY_TEETH,
                CHART_TABLE,
                chart_id,
                Some(&owner.patient_id),
                command_id,
            )?;
            Ok(show_primary_result(chart_id, previous))
        },
    )
}

pub fn undo_show_primary_teeth(
    db: &Db,
    request: &commands::CommandRequest,
    undone_command_id: &str,
) -> Result<String, CommandError> {
    let chart_id = chart_of_show_primary_command(db, undone_command_id)?;
    let patient_id = match chart_id.as_deref() {
        Some(chart_id) => crate::clinical::patient_of_chart(db, chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        UNDO_SHOW_PRIMARY_TEETH,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, ClinicalError> {
            let (chart_id, previous) = show_primary_undo_target(db, undone_command_id)?;
            let owner = crate::clinical::writable_chart(db, &chart_id)?;
            let current = chart_shows_primary_teeth(db, &chart_id)?;
            write_show_primary_teeth(db, &chart_id, previous, current)?;
            commands::audit_success(
                db,
                request,
                UNDO_SHOW_PRIMARY_TEETH,
                CHART_TABLE,
                &chart_id,
                Some(&owner.patient_id),
                command_id,
            )?;
            Ok(show_primary_result(&chart_id, current))
        },
    )
}

pub fn chart_of_show_primary_command(
    db: &Db,
    command_id: &str,
) -> Result<Option<String>, ClinicalError> {
    let Some((operation, result)) = show_primary_command(db, command_id)? else {
        return Ok(None);
    };
    if operation != SET_SHOW_PRIMARY_TEETH {
        return Ok(None);
    }
    Ok(split_show_primary_result(&result).map(|(chart_id, _)| chart_id))
}

fn chart_shows_primary_teeth(db: &Db, chart_id: &str) -> Result<bool, ClinicalError> {
    let flag: i64 = db
        .conn()
        .query_row(
            "SELECT show_primary_teeth FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    Ok(flag != 0)
}

fn write_show_primary_teeth(
    db: &Db,
    chart_id: &str,
    show: bool,
    previous: bool,
) -> Result<(), ClinicalError> {
    let changed = db.conn().execute(
        "UPDATE chart SET show_primary_teeth = ?1 WHERE id = ?2",
        params![i64::from(show), chart_id],
    )?;
    if changed == 0 && previous != show {
        return Err(ClinicalError::UnknownChart);
    }
    Ok(())
}

fn show_primary_result(chart_id: &str, replaced: bool) -> String {
    format!("{chart_id}:{}", i64::from(replaced))
}

fn show_primary_command(
    db: &Db,
    command_id: &str,
) -> Result<Option<(String, String)>, ClinicalError> {
    Ok(db
        .conn()
        .query_row(
            "SELECT operation, result FROM command WHERE id = ?1",
            [command_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn show_primary_undo_target(db: &Db, command_id: &str) -> Result<(String, bool), ClinicalError> {
    let Some((operation, result)) = show_primary_command(db, command_id)? else {
        return Err(ClinicalError::UnknownShowPrimaryCommand);
    };
    if operation != SET_SHOW_PRIMARY_TEETH {
        return Err(ClinicalError::UnknownShowPrimaryCommand);
    }
    split_show_primary_result(&result).ok_or(ClinicalError::UnknownShowPrimaryCommand)
}

fn split_show_primary_result(result: &str) -> Option<(String, bool)> {
    let (chart_id, flag) = result.rsplit_once(':')?;
    let show = match flag {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    if chart_id.is_empty() {
        None
    } else {
        Some((chart_id.to_string(), show))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ChartEntryStreamPayload")]
pub enum ChartEntryStream {
    Procedure,
    Finding,
}

impl ChartEntryStream {
    fn as_str(self) -> &'static str {
        match self {
            ChartEntryStream::Procedure => StreamType::Procedure.as_str(),
            ChartEntryStream::Finding => StreamType::Finding.as_str(),
        }
    }

    fn rank(self) -> u8 {
        match self {
            ChartEntryStream::Finding => FINDING_BEFORE_PROCEDURE,
            ChartEntryStream::Procedure => PROCEDURE_AFTER_FINDING,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartEntryAction {
    Procedure(ProcedureEvent),
    Finding(FindingEvent),
}

pub(crate) fn procedure_event_allowed_for_kind(event: ProcedureEvent, is_extraction: bool) -> bool {
    event != ProcedureEvent::ReviseCause || is_extraction
}

fn allowed_procedure_actions(status: &str, is_extraction: bool) -> Vec<ProcedureEvent> {
    let state = ProcedureState::parse(status);
    procedure_lifecycle::allowed_actions(state, &ProcedureContext)
        .into_iter()
        .filter(|event| procedure_event_allowed_for_kind(*event, is_extraction))
        .collect()
}

fn allowed_finding_actions(status: &str) -> Vec<FindingEvent> {
    let state = FindingState::parse(status);
    finding_lifecycle::allowed_actions(state, &FindingContext)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartEntryRef {
    pub id: String,
    pub stream: ChartEntryStream,
    pub command_id: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub kind: String,
    pub material: Option<Material>,
    pub label: String,
    pub status: String,
    pub date: NaiveDate,
    pub provider: Option<String>,
    pub position: i64,
    pub undoable_by_reader: bool,
    pub undo_command_id: Option<String>,
    pub is_extraction: bool,
}

impl ChartEntryRef {
    pub fn allowed_actions(&self) -> Vec<ChartEntryAction> {
        match self.stream {
            ChartEntryStream::Procedure => {
                allowed_procedure_actions(&self.status, self.is_extraction)
                    .into_iter()
                    .map(ChartEntryAction::Procedure)
                    .collect()
            }
            ChartEntryStream::Finding => allowed_finding_actions(&self.status)
                .into_iter()
                .map(ChartEntryAction::Finding)
                .collect(),
        }
    }

    pub fn enter_in_error_refusal(&self) -> Option<String> {
        match self.stream {
            ChartEntryStream::Procedure => {
                let state = ProcedureState::parse(&self.status);
                procedure_lifecycle::transition(
                    state,
                    ProcedureEvent::EnterInError,
                    &ProcedureContext,
                )
                .err()
                .map(|refusal| refusal.to_string())
            }
            ChartEntryStream::Finding => {
                let state = FindingState::parse(&self.status);
                finding_lifecycle::transition(state, FindingEvent::EnterInError, &FindingContext)
                    .err()
                    .map(|refusal| refusal.to_string())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartStop {
    pub date: NaiveDate,
    pub pinned: bool,
}

pub fn chart_entries(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<ChartEntryRef>, CommandError> {
    commands::read(
        db,
        reader,
        CHART_ENTRIES,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| listed_entries(db, chart_id, reader.user_id),
    )
}

pub fn chart_stops(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<ChartStop>, CommandError> {
    commands::read(
        db,
        reader,
        CHART_STOPS,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| listed_stops(db, chart_id),
    )
}

fn procedure_code_effect(
    db: &Db,
    procedure_code_id: &str,
) -> Result<Option<ChartEffect>, ClinicalError> {
    Ok(db
        .conn()
        .query_row(
            "SELECT chart_effect FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| parsed_optional(row, 0, ChartEffect::parse),
        )
        .optional()?
        .flatten())
}

pub(crate) fn procedure_code_is_presence_mark(
    db: &Db,
    procedure_code_id: &str,
) -> Result<bool, ClinicalError> {
    let effect = procedure_code_effect(db, procedure_code_id)?;
    Ok(effect.is_some_and(|effect| effect.mark(Legend::Completed, None).is_presence_mark()))
}

pub(crate) fn procedure_code_is_extraction(
    db: &Db,
    procedure_code_id: &str,
) -> Result<bool, ClinicalError> {
    let effect = procedure_code_effect(db, procedure_code_id)?;
    Ok(matches!(effect, Some(ChartEffect::Extraction)))
}

pub(crate) fn finding_is_presence_mark(
    finding_type: FindingType,
    missing_reason: Option<MissingReason>,
) -> bool {
    finding_mark(finding_type, missing_reason).is_presence_mark()
}

pub(crate) fn applied_missing_tooth_override<'a>(
    db: &Db,
    chart_id: &str,
    target: Option<&AnatomicalTargetInput>,
    is_presence_mark: bool,
    missing_tooth_override: Option<&'a str>,
) -> Result<Option<&'a str>, ClinicalError> {
    if let Some(reason) = missing_tooth_override {
        clinical_corrections::require_reason(reason)?;
    }
    let Some(designation) = target
        .filter(|target| tooth_slot(target).is_some())
        .and_then(|target| target.tooth)
    else {
        return Ok(None);
    };
    if is_presence_mark {
        return Ok(None);
    }
    let today = chart_building_today(db, chart_id)?;
    let before_entry = computed_chart_state(db, chart_id, today, None)?;
    let shown_missing = before_entry
        .tooth(designation)
        .filter(|tooth| matches!(tooth.presence, Presence::Missing { .. }));
    match (shown_missing, missing_tooth_override) {
        (None, _) => Ok(None),
        (Some(_), Some(reason)) => Ok(Some(reason)),
        (Some(tooth), None) => Err(ClinicalError::ToothShownMissing {
            tooth: tooth.tooth.clone(),
        }),
    }
}

pub(crate) fn computed_chart_state(
    db: &Db,
    chart_id: &str,
    as_of: NaiveDate,
    selected_plan: Option<SelectedPlan>,
) -> Result<ChartState, ClinicalError> {
    let birth_date = chart_birth_date(db, chart_id)?;
    if let Some(plan) = selected_plan {
        require_plan_version_on_chart(db, plan.version_id, chart_id)?;
    }
    let mut recorded = recorded_findings(db, chart_id, as_of)?;
    recorded.extend(recorded_procedures(db, chart_id, as_of)?);
    recorded.sort_by(|left, right| left.order.cmp(&right.order));
    let mut chart = ChartBuilder::new();
    for recorded in &recorded {
        chart.record(recorded.mark, &recorded.entry);
    }
    let drawing = match selected_plan {
        Some(plan) => planned_for_view(db, chart_id, plan, as_of)?,
        None => PlanDrawing {
            applied: Vec::new(),
            faded: Vec::new(),
        },
    };
    for planned in &drawing.applied {
        chart.record(
            planned
                .effect
                .map(|effect| effect.mark(Legend::Planned, None)),
            &planned.entry,
        );
    }
    chart.hide_layers_on_missing_teeth(birth_date, as_of);
    for planned in &drawing.faded {
        chart.overlay(planned);
    }
    let mut state = chart.finish(as_of, birth_date);
    state.show_primary_teeth = chart_shows_primary_teeth(db, chart_id)?;
    state.history_dates = history_dates(db, chart_id, as_of)?;
    Ok(state)
}

fn chart_building_today(db: &Db, chart_id: &str) -> Result<NaiveDate, ClinicalError> {
    let office_id: String = db
        .conn()
        .query_row(
            "SELECT patient.home_office_id FROM chart \
             JOIN patient ON patient.id = chart.patient_id WHERE chart.id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    Ok(local_time::local_today(db, &office_id)?)
}

fn planned_for_view(
    db: &Db,
    chart_id: &str,
    plan: SelectedPlan,
    as_of: NaiveDate,
) -> Result<PlanDrawing, ClinicalError> {
    let items = plan_items(db, plan.version_id, as_of)?;
    let mut visits: Vec<i64> = items.iter().map(PlannedEntry::visit).collect();
    visits.dedup();
    let last_visit = visits.last().copied().unwrap_or_default();
    let several_visits = visits.len() > 1;
    let current_visit = items
        .iter()
        .find(|item| item.open)
        .map_or(last_visit, PlannedEntry::visit);
    let step = match plan.view {
        PlanView::Current => Some(current_visit),
        PlanView::Visit(step) if several_visits && (1..=last_visit).contains(&step) => Some(step),
        PlanView::Visit(step) if !several_visits && step == last_visit => Some(step),
        PlanView::Visit(_) => return Err(ClinicalError::PlanVisitOutOfRange),
        PlanView::After if several_visits => None,
        PlanView::After => return Err(ClinicalError::AfterPlanViewNeedsSeveralVisits),
    };
    if as_of != chart_building_today(db, chart_id)? {
        return Ok(PlanDrawing {
            applied: Vec::new(),
            faded: Vec::new(),
        });
    }
    let (mut applied, mut faded) = (Vec::new(), Vec::new());
    for item in items.into_iter().filter(|item| item.open) {
        match step {
            Some(step) if item.visit() == step => faded.push(item),
            Some(step) if item.visit() > step => {}
            _ => applied.push(item),
        }
    }
    Ok(PlanDrawing { applied, faded })
}

fn chart_birth_date(db: &Db, chart_id: &str) -> Result<Option<NaiveDate>, ClinicalError> {
    let birth_date: Option<SqlDate> = db
        .conn()
        .query_row(
            "SELECT person.birth_date FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id \
             WHERE chart.id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ClinicalError::UnknownChart)?;
    Ok(birth_date.map(|date| date.0))
}

fn require_plan_version_on_chart(
    db: &Db,
    version_id: &str,
    chart_id: &str,
) -> Result<(), ClinicalError> {
    let plan_chart_id =
        chart_events::plan::version_chart_id(db, version_id)?.ok_or(ClinicalError::UnknownPlan)?;
    if plan_chart_id == chart_id {
        Ok(())
    } else {
        Err(ClinicalError::ItemOnAnotherChart)
    }
}

fn parsed<T>(row: &Row, index: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    parse(&text).ok_or(rusqlite::Error::InvalidColumnType(index, text, Type::Text))
}

pub(crate) fn parsed_optional<T>(
    row: &Row,
    index: usize,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    parse_stored(row.get(index)?, index, parse)
}

fn parse_stored<T>(
    text: Option<String>,
    index: usize,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    text.map(|text| parse(&text).ok_or(rusqlite::Error::InvalidColumnType(index, text, Type::Text)))
        .transpose()
}

fn recorded_findings(
    db: &Db,
    chart_id: &str,
    as_of: NaiveDate,
) -> rusqlite::Result<Vec<RecordedEntry>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT finding.id, finding.finding_type, finding.observed_on, created.position, \
                finding.material, finding.label, finding.missing_reason, finding.alloy \
         FROM finding \
         CROSS {created} \
         WHERE finding.chart_id IN ({charts}) AND finding.status <> ?2 AND finding.observed_on <= ?3 \
           AND (finding.resolved_on IS NULL OR finding.resolved_on > ?3)",
        created = chart_events::creating_event_join("created", StreamType::Finding, "finding.id"),
    ))?;
    statement
        .query_map(
            params![chart_id, FINDING_ENTERED_IN_ERROR, SqlDate(as_of)],
            |row| {
                let id: String = row.get(0)?;
                let finding_type = parsed(row, 1, FindingType::parse)?;
                let missing_reason = parsed_optional(row, 6, MissingReason::parse)?;
                let observed_on: SqlDate = row.get(2)?;
                Ok(RecordedEntry {
                    id: id.clone(),
                    order: EntryOrder {
                        date: observed_on.0,
                        rank: EntryRank::Finding,
                        position: row.get(3)?,
                    },
                    mark: Some(finding_mark(finding_type, missing_reason)),
                    entry: ChartEntry {
                        source: EntryId::Finding(id),
                        material: parsed_optional(row, 4, Material::parse)?,
                        alloy: parsed_optional(row, 7, AlloyGrade::parse)?,
                        label: row.get(5)?,
                        visit: None,
                        subject: LayerSubject::FindingType(finding_type),
                        legend: finding_legend(finding_type),
                        referred: false,
                        targets: Vec::new(),
                    },
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()
        .and_then(|entries| with_targets(db, FINDING_OWNER_COLUMN, entries))
}

fn with_targets(
    db: &Db,
    owner_column: &str,
    entries: Vec<RecordedEntry>,
) -> rusqlite::Result<Vec<RecordedEntry>> {
    entries
        .into_iter()
        .map(|recorded| {
            let targets = owned_targets(db, owner_column, &recorded.id)?;
            Ok(RecordedEntry {
                entry: ChartEntry {
                    targets,
                    ..recorded.entry
                },
                ..recorded
            })
        })
        .collect()
}

fn history_dates(db: &Db, chart_id: &str, as_of: NaiveDate) -> rusqlite::Result<Vec<HistoryDate>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT procedure.service_date, procedurecode.id, procedurecode.code \
         FROM procedure \
         CROSS JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
         CROSS {created} \
         WHERE procedure.chart_id IN ({charts}) AND procedure.status = ?2 \
           AND procedurecode.history_kind = ?3 \
           AND procedure.service_date <= ?4 \
         ORDER BY procedure.service_date DESC, created.position DESC \
         LIMIT 1",
        created =
            chart_events::creating_event_join("created", StreamType::Procedure, "procedure.id"),
    ))?;
    let mut dates = Vec::new();
    for kind in HistoryKind::ALL {
        let latest = statement
            .query_row(
                params![chart_id, COMPLETED_STATUS, kind.as_str(), SqlDate(as_of)],
                |row| {
                    Ok((
                        row.get::<_, SqlDate>(0)?.0,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((service_date, code_id, code)) = latest {
            dates.push(HistoryDate {
                kind,
                service_date,
                description: procedure_codes::description_on(db, &code_id, service_date)?,
                code,
            });
        }
    }
    Ok(dates)
}

fn recorded_procedures(
    db: &Db,
    chart_id: &str,
    as_of: NaiveDate,
) -> rusqlite::Result<Vec<RecordedEntry>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT procedure.id, procedure.service_date, created.position, \
                procedurecode.chart_effect, procedurecode.code, procedure.material, procedure.alloy, \
                procedure.procedure_code_id, procedure.missing_reason \
         FROM procedure \
         CROSS JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
         CROSS {created} \
         WHERE procedure.chart_id IN ({charts}) AND procedure.status <> ?2 \
           AND procedure.service_date <= ?3",
        created =
            chart_events::creating_event_join("created", StreamType::Procedure, "procedure.id"),
    ))?;
    statement
        .query_map(
            params![chart_id, PROCEDURE_ENTERED_IN_ERROR, SqlDate(as_of)],
            |row| {
                let id: String = row.get(0)?;
                let service_date: SqlDate = row.get(1)?;
                let stated_cause = parsed_optional(row, 8, MissingReason::parse)?;
                Ok(RecordedEntry {
                    id: id.clone(),
                    order: EntryOrder {
                        date: service_date.0,
                        rank: EntryRank::Procedure,
                        position: row.get(2)?,
                    },
                    mark: parsed_optional(row, 3, ChartEffect::parse)?
                        .map(|effect| effect.mark(Legend::Completed, stated_cause)),
                    entry: ChartEntry {
                        source: EntryId::Procedure(id),
                        material: parsed_optional(row, 5, Material::parse)?,
                        alloy: parsed_optional(row, 6, AlloyGrade::parse)?,
                        label: None,
                        visit: None,
                        subject: LayerSubject::ProcedureCode {
                            code: row.get(4)?,
                            description: procedure_codes::description_on(
                                db,
                                &row.get::<_, String>(7)?,
                                service_date.0,
                            )?,
                        },
                        legend: Legend::Completed,
                        referred: false,
                        targets: Vec::new(),
                    },
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()
        .and_then(|entries| with_targets(db, PROCEDURE_OWNER_COLUMN, entries))
}

fn plan_items(db: &Db, version_id: &str, as_of: NaiveDate) -> rusqlite::Result<Vec<PlannedEntry>> {
    chart_events::plan::chart_item_rows(db, version_id)?
        .into_iter()
        .map(|row| {
            let targets = owned_targets(db, PLAN_ITEM_OWNER_COLUMN, &row.id)?;
            Ok(PlannedEntry {
                effect: parse_stored(row.chart_effect, 2, ChartEffect::parse)?,
                open: row.open,
                entry: ChartEntry {
                    source: EntryId::PlanItem(row.id),
                    material: parse_stored(row.material, 4, Material::parse)?,
                    alloy: parse_stored(row.alloy, 5, AlloyGrade::parse)?,
                    label: None,
                    visit: Some(row.phase),
                    subject: LayerSubject::ProcedureCode {
                        description: procedure_codes::description_on(
                            db,
                            &row.procedure_code_id,
                            as_of,
                        )?,
                        code: row.code,
                    },
                    legend: Legend::Planned,
                    referred: row.referred,
                    targets,
                },
            })
        })
        .collect()
}

fn listed_entries(
    db: &Db,
    chart_id: &str,
    reader_id: &str,
) -> Result<Vec<ChartEntryRef>, ClinicalError> {
    chart_birth_date(db, chart_id)?;
    let mut drafts = finding_drafts(db, chart_id)?;
    drafts.extend(procedure_drafts(db, chart_id)?);
    drafts.sort_by(|left, right| {
        left.date
            .cmp(&right.date)
            .then(left.stream.rank().cmp(&right.stream.rank()))
            .then(left.position.cmp(&right.position))
    });
    let mut undoable_by_command: BTreeMap<String, bool> = BTreeMap::new();
    drafts
        .into_iter()
        .map(|draft| draft.finish(db, reader_id, &mut undoable_by_command))
        .collect()
}

fn listed_stops(db: &Db, chart_id: &str) -> Result<Vec<ChartStop>, ClinicalError> {
    let today = chart_building_today(db, chart_id)?;
    let mut dates = entry_dates(db, chart_id)?;
    dates.insert(today);
    Ok(dates
        .into_iter()
        .map(|date| ChartStop {
            date,
            pinned: date == today,
        })
        .collect())
}

struct EntryDraft {
    id: String,
    stream: ChartEntryStream,
    kind: String,
    tooth: Option<String>,
    surfaces: Option<String>,
    region_kind: Option<String>,
    region: Option<String>,
    material: Option<Material>,
    label: String,
    status: String,
    date: NaiveDate,
    position: i64,
    provider: Option<String>,
    creating_command_id: String,
    is_extraction: bool,
}

impl EntryDraft {
    fn finish(
        self,
        db: &Db,
        reader_id: &str,
        undoable_by_command: &mut BTreeMap<String, bool>,
    ) -> Result<ChartEntryRef, ClinicalError> {
        let command_id = latest_counting_event(db, self.stream, &self.id)?.unwrap_or_default();
        let undoable_by_reader = cached_undoable(
            db,
            reader_id,
            &self.creating_command_id,
            undoable_by_command,
        )?;
        let undo_command_id = undoable_by_reader.then_some(self.creating_command_id);
        Ok(ChartEntryRef {
            id: self.id,
            stream: self.stream,
            command_id,
            tooth: self.tooth,
            surfaces: self.surfaces,
            region_kind: self.region_kind,
            region: self.region,
            kind: self.kind,
            material: self.material,
            label: self.label,
            status: self.status,
            date: self.date,
            provider: self.provider,
            position: self.position,
            undoable_by_reader,
            undo_command_id,
            is_extraction: self.is_extraction,
        })
    }
}

fn cached_undoable(
    db: &Db,
    reader_id: &str,
    creating_command_id: &str,
    cache: &mut BTreeMap<String, bool>,
) -> Result<bool, ClinicalError> {
    if let Some(&cached) = cache.get(creating_command_id) {
        return Ok(cached);
    }
    let can_undo =
        clinical_corrections::reader_can_undo_creating_command(db, reader_id, creating_command_id)?;
    Ok(*cache
        .entry(creating_command_id.to_string())
        .or_insert(can_undo))
}

fn finding_drafts(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<EntryDraft>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT finding.id, finding.finding_type, finding.label, finding.status, \
                finding.observed_on, finding.material, created.position, \
                target.tooth, target.surfaces, target.region_kind, target.region, \
                created.command_id, NULL, NULL \
         FROM finding \
         CROSS {created} \
         LEFT JOIN anatomical_target target ON target.id = ( \
             SELECT picked.id FROM anatomical_target picked \
             WHERE picked.finding_id = finding.id ORDER BY picked.id LIMIT 1) \
         WHERE finding.chart_id IN ({charts}) AND finding.status <> ?2",
        charts = crate::patient_merge::chart_with_merged_subquery("?1"),
        created = chart_events::creating_event_join("created", StreamType::Finding, "finding.id"),
    ))?;
    statement
        .query_map(params![chart_id, FINDING_ENTERED_IN_ERROR], |row| {
            draft_row(row, ChartEntryStream::Finding)
        })?
        .collect()
}

fn procedure_drafts(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<EntryDraft>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT procedure.id, COALESCE(procedurecode.chart_effect, procedurecode.code), \
                procedurecode.code, procedure.status, procedure.service_date, \
                procedure.material, created.position, \
                target.tooth, target.surfaces, target.region_kind, target.region, \
                created.command_id, provider.name, procedurecode.chart_effect \
         FROM procedure \
         CROSS JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
         CROSS JOIN provider ON provider.id = procedure.provider_id \
         CROSS {created} \
         LEFT JOIN anatomical_target target ON target.id = ( \
             SELECT picked.id FROM anatomical_target picked \
             WHERE picked.procedure_id = procedure.id ORDER BY picked.id LIMIT 1) \
         WHERE procedure.chart_id IN ({charts}) AND procedure.status <> ?2",
        charts = crate::patient_merge::chart_with_merged_subquery("?1"),
        created =
            chart_events::creating_event_join("created", StreamType::Procedure, "procedure.id"),
    ))?;
    statement
        .query_map(params![chart_id, PROCEDURE_ENTERED_IN_ERROR], |row| {
            draft_row(row, ChartEntryStream::Procedure)
        })?
        .collect()
}

fn draft_row(row: &Row, stream: ChartEntryStream) -> rusqlite::Result<EntryDraft> {
    let label: Option<String> = row.get(2)?;
    let date: SqlDate = row.get(4)?;
    let effect = parsed_optional(row, 13, ChartEffect::parse)?;
    Ok(EntryDraft {
        id: row.get(0)?,
        stream,
        kind: row.get(1)?,
        label: label.unwrap_or_default(),
        status: row.get(3)?,
        date: date.0,
        material: parsed_optional(row, 5, Material::parse)?,
        position: row.get(6)?,
        tooth: row.get(7)?,
        surfaces: row.get(8)?,
        region_kind: row.get(9)?,
        region: row.get(10)?,
        creating_command_id: row.get(11)?,
        provider: row.get(12)?,
        is_extraction: matches!(effect, Some(ChartEffect::Extraction)),
    })
}

fn latest_counting_event(
    db: &Db,
    stream: ChartEntryStream,
    stream_id: &str,
) -> Result<Option<String>, ClinicalError> {
    Ok(chart_events::latest_command_id(
        db,
        stream.as_str(),
        stream_id,
        ENTERED_IN_ERROR_EVENT,
    )?)
}

fn entry_dates(db: &Db, chart_id: &str) -> rusqlite::Result<BTreeSet<NaiveDate>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT service_date FROM procedure WHERE chart_id IN ({charts}) AND status <> ?2 \
         UNION SELECT observed_on FROM finding WHERE chart_id IN ({charts}) AND status <> ?3"
    ))?;
    statement
        .query_map(
            params![
                chart_id,
                PROCEDURE_ENTERED_IN_ERROR,
                FINDING_ENTERED_IN_ERROR
            ],
            |row| {
                let date: SqlDate = row.get(0)?;
                Ok(date.0)
            },
        )?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(stream: ChartEntryStream, status: &str, is_extraction: bool) -> ChartEntryRef {
        ChartEntryRef {
            id: "e1".to_string(),
            stream,
            command_id: "c1".to_string(),
            tooth: Some("14".to_string()),
            surfaces: None,
            region_kind: None,
            region: None,
            kind: if is_extraction {
                "extraction".to_string()
            } else {
                "D2391".to_string()
            },
            material: None,
            label: "Sample".to_string(),
            status: status.to_string(),
            date: NaiveDate::from_ymd_opt(2026, 3, 15).unwrap(),
            provider: None,
            position: 1,
            undoable_by_reader: false,
            undo_command_id: None,
            is_extraction,
        }
    }

    #[test]
    fn procedure_revise_cause_offered_only_for_completed_extraction() {
        let extraction = sample_entry(ChartEntryStream::Procedure, COMPLETED_STATUS, true);
        let non_extraction = sample_entry(ChartEntryStream::Procedure, COMPLETED_STATUS, false);
        let in_error = sample_entry(
            ChartEntryStream::Procedure,
            PROCEDURE_ENTERED_IN_ERROR,
            true,
        );

        assert!(
            extraction
                .allowed_actions()
                .contains(&ChartEntryAction::Procedure(ProcedureEvent::ReviseCause))
        );
        assert!(
            !non_extraction
                .allowed_actions()
                .contains(&ChartEntryAction::Procedure(ProcedureEvent::ReviseCause))
        );
        assert!(extraction.enter_in_error_refusal().is_none());
        assert!(in_error.allowed_actions().is_empty());
        assert!(in_error.enter_in_error_refusal().is_some());
    }

    #[test]
    fn finding_actions_and_refusal_follow_finding_lifecycle() {
        let recorded = sample_entry(ChartEntryStream::Finding, "recorded", false);
        let in_error = sample_entry(ChartEntryStream::Finding, FINDING_ENTERED_IN_ERROR, false);

        assert!(
            recorded
                .allowed_actions()
                .contains(&ChartEntryAction::Finding(FindingEvent::Resolve))
        );
        assert!(recorded.enter_in_error_refusal().is_none());
        assert!(in_error.allowed_actions().is_empty());
        assert!(in_error.enter_in_error_refusal().is_some());
    }
}
