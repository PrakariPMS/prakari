use std::collections::BTreeSet;

use rusqlite::OptionalExtension;

use crate::clinical::AnatomicalTargetInput;
use crate::db::Db;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreatmentArea {
    None,
    Mouth,
    Arch,
    Quadrant,
    Sextant,
    Tooth,
    ToothRange,
    Surface,
}

impl TreatmentArea {
    fn parse(text: &str) -> Option<TreatmentArea> {
        match text {
            "none" => Some(TreatmentArea::None),
            "mouth" => Some(TreatmentArea::Mouth),
            "arch" => Some(TreatmentArea::Arch),
            "quadrant" => Some(TreatmentArea::Quadrant),
            "sextant" => Some(TreatmentArea::Sextant),
            "tooth" => Some(TreatmentArea::Tooth),
            "tooth_range" => Some(TreatmentArea::ToothRange),
            "surface" => Some(TreatmentArea::Surface),
            _ => None,
        }
    }

    fn needs_tooth(self) -> bool {
        matches!(
            self,
            TreatmentArea::Tooth | TreatmentArea::ToothRange | TreatmentArea::Surface
        )
    }

    fn accepts(self, kind: TargetKind) -> bool {
        match self {
            TreatmentArea::None | TreatmentArea::Mouth => kind == TargetKind::WholeMouth,
            TreatmentArea::Arch => kind == TargetKind::Arch,
            TreatmentArea::Quadrant => kind == TargetKind::Quadrant,
            TreatmentArea::Sextant => kind == TargetKind::Sextant,
            TreatmentArea::Tooth | TreatmentArea::ToothRange | TreatmentArea::Surface => {
                kind == TargetKind::Tooth
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeAnatomyWarning {
    TargetNotForTreatmentArea { treatment_area: TreatmentArea },
    ToothTargetMissing,
    SurfacesMissing,
    SurfacesNotExpected,
    SurfaceCountMismatch { expected: i64, actual: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Tooth,
    WholeMouth,
    Arch,
    Quadrant,
    Sextant,
}

struct CodeAnatomy {
    treatment_area: Option<TreatmentArea>,
    surface_count: Option<i64>,
}

pub fn check(
    db: &Db,
    procedure_code_id: &str,
    target: Option<&AnatomicalTargetInput>,
) -> rusqlite::Result<Vec<CodeAnatomyWarning>> {
    Ok(read_anatomy(db, procedure_code_id)?
        .map(|anatomy| anatomy.warnings(target))
        .unwrap_or_default())
}

pub(crate) fn treatment_area(
    db: &Db,
    procedure_code_id: &str,
) -> rusqlite::Result<Option<TreatmentArea>> {
    Ok(read_anatomy(db, procedure_code_id)?.and_then(|anatomy| anatomy.treatment_area))
}

fn read_anatomy(db: &Db, procedure_code_id: &str) -> rusqlite::Result<Option<CodeAnatomy>> {
    db.conn()
        .query_row(
            "SELECT treatment_area, surface_count FROM procedurecode WHERE id = ?1",
            [procedure_code_id],
            |row| {
                let treatment_area: Option<String> = row.get(0)?;
                Ok(CodeAnatomy {
                    treatment_area: treatment_area.as_deref().and_then(TreatmentArea::parse),
                    surface_count: row.get(1)?,
                })
            },
        )
        .optional()
}

fn target_kind(target: &AnatomicalTargetInput) -> Option<TargetKind> {
    if target.tooth.is_some() {
        return Some(TargetKind::Tooth);
    }
    match target.region_kind? {
        "whole_mouth" => Some(TargetKind::WholeMouth),
        "arch" => Some(TargetKind::Arch),
        "quadrant" => Some(TargetKind::Quadrant),
        "sextant" => Some(TargetKind::Sextant),
        _ => None,
    }
}

fn distinct_surfaces(target: &AnatomicalTargetInput) -> i64 {
    let letters: BTreeSet<char> = target
        .surfaces
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .map(|letter| letter.to_ascii_uppercase())
        .collect();
    letters.len() as i64
}

impl CodeAnatomy {
    fn warnings(&self, target: Option<&AnatomicalTargetInput>) -> Vec<CodeAnatomyWarning> {
        let kind = target.and_then(target_kind);
        let surfaces = target.map_or(0, distinct_surfaces);
        let mut warnings = Vec::new();
        if let Some(area) = self.treatment_area {
            match kind {
                Some(kind) if !area.accepts(kind) => {
                    warnings.push(CodeAnatomyWarning::TargetNotForTreatmentArea {
                        treatment_area: area,
                    });
                }
                None if area.needs_tooth() => warnings.push(CodeAnatomyWarning::ToothTargetMissing),
                _ => {}
            }
            if area == TreatmentArea::Surface && kind == Some(TargetKind::Tooth) && surfaces == 0 {
                warnings.push(CodeAnatomyWarning::SurfacesMissing);
            }
            if area != TreatmentArea::Surface && surfaces > 0 {
                warnings.push(CodeAnatomyWarning::SurfacesNotExpected);
            }
        }
        let surface_code_without_surfaces =
            self.treatment_area == Some(TreatmentArea::Surface) && surfaces == 0;
        if let Some(expected) = self.surface_count
            && surfaces != expected
            && !surface_code_without_surfaces
        {
            warnings.push(CodeAnatomyWarning::SurfaceCountMismatch {
                expected,
                actual: surfaces,
            });
        }
        warnings
    }
}
