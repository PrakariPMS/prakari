use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::OptionalExtension;

use crate::commands::{PatientSight, Reader};
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::patients::display_name;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "prescriptions";
const WITHHELD: &str = "Withheld";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '1',
    title: "Prescribing",
    group: ReportGroup::Clinical,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::None,
    filters: &[Filter::Provider, Filter::Patient],
    required_filters: &[],
    row_audit_table: Some("prescription"),
    group_by: &[],
    run,
};

struct LoadedPrescription {
    id: String,
    patient_id: String,
    office_id: String,
    prescriber_provider_id: String,
    prescriber_name: String,
    patient_first: String,
    patient_last: String,
    drug_name: String,
    strength: String,
    quantity: String,
    dea_schedule: Option<String>,
    pregnancy_category: Option<String>,
    written_on: NaiveDate,
    allergy_override_allergen: Option<String>,
    allergy_override_reaction: Option<String>,
    allergy_override_reason: Option<String>,
    pregnancy_warning_acknowledged: bool,
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("date", "Date", ColumnKind::Date, None, false),
        column("prescriber", "Prescriber", ColumnKind::Text, None, false),
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("drug", "Drug", ColumnKind::Text, None, false),
        column("quantity", "Quantity", ColumnKind::Text, None, false),
        column("controlled", "Controlled", ColumnKind::Text, None, false),
        column("safety", "Safety", ColumnKind::Text, None, false),
        column("annotations", "Annotations", ColumnKind::Text, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Controlled",
            "DEA Schedule II through V prescriptions are flagged for review.",
        ),
        (
            "Immutability",
            "Transmitted prescriptions cannot be altered or deleted; post-transmission notes are recorded as append-only annotations.",
        ),
        (
            "Patient",
            "Reads Withheld for a reader who may not view the patient's record.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn controlled_label(schedule: Option<&str>) -> String {
    match schedule {
        Some(value) => format!("Review — Schedule {value}"),
        None => "No".to_string(),
    }
}

fn safety_cell(row: &LoadedPrescription) -> Cell {
    let mut parts = Vec::new();
    if let (Some(allergen), Some(reason)) = (
        row.allergy_override_allergen.as_deref(),
        row.allergy_override_reason.as_deref(),
    ) {
        let reaction_part = row
            .allergy_override_reaction
            .as_deref()
            .map(|reaction| format!(" / {reaction}"))
            .unwrap_or_default();
        parts.push(format!(
            "Allergy override ({allergen}{reaction_part}): {reason}"
        ));
    }
    if row.pregnancy_warning_acknowledged {
        let category = row.pregnancy_category.as_deref().unwrap_or("D");
        parts.push(format!("Pregnancy risk acknowledged (Category {category})"));
    }
    if parts.is_empty() {
        Cell::Empty
    } else {
        Cell::Text(parts.join("; "))
    }
}

fn annotations_cell(notes: Option<&Vec<String>>) -> Cell {
    match notes.and_then(|list| list.last().map(|latest| (list.len(), latest))) {
        None => Cell::Empty,
        Some((count, latest)) => Cell::Text(format!("{count}: {latest}")),
    }
}

fn load_prescriptions(db: &Db) -> rusqlite::Result<Vec<LoadedPrescription>> {
    let mut statement = db.conn().prepare(
        "SELECT p.id, p.patient_id, p.office_id, p.prescriber_provider_id, provider.name, \
                person.first_name, person.last_name, p.drug_name, p.strength, p.quantity, \
                p.dea_schedule, p.pregnancy_category, p.written_on, \
                p.allergy_override_allergen, p.allergy_override_reaction, p.allergy_override_reason, \
                p.pregnancy_warning_acknowledged \
         FROM prescription AS p \
         JOIN provider ON provider.id = p.prescriber_provider_id \
         JOIN patient ON patient.id = p.patient_id \
         JOIN person ON person.id = patient.person_id \
         ORDER BY p.written_on DESC, p.position DESC",
    )?;
    statement
        .query_map([], |row| {
            Ok(LoadedPrescription {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                office_id: row.get(2)?,
                prescriber_provider_id: row.get(3)?,
                prescriber_name: row.get(4)?,
                patient_first: row.get(5)?,
                patient_last: row.get(6)?,
                drug_name: row.get(7)?,
                strength: row.get(8)?,
                quantity: row.get(9)?,
                dea_schedule: row.get(10)?,
                pregnancy_category: row.get(11)?,
                written_on: row.get::<_, SqlDate>(12)?.0,
                allergy_override_allergen: row.get(13)?,
                allergy_override_reaction: row.get(14)?,
                allergy_override_reason: row.get(15)?,
                pregnancy_warning_acknowledged: row.get::<_, i64>(16)? != 0,
            })
        })?
        .collect()
}

fn load_annotations(db: &Db) -> rusqlite::Result<BTreeMap<String, Vec<String>>> {
    let mut statement = db.conn().prepare(
        "SELECT prescription_id, note FROM prescription_annotation ORDER BY position ASC",
    )?;
    let rows: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (prescription_id, note) in rows {
        grouped.entry(prescription_id).or_default().push(note);
    }
    Ok(grouped)
}

fn provider_name(db: &Db, provider_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()
}

fn patient_label(db: &Db, reader: &Reader, patient_id: &str) -> rusqlite::Result<String> {
    let may_view =
        PatientSight::of(db, reader.user_id, patient_id)?.holds(db, Permission::PatientView)?;
    if !may_view {
        return Ok(WITHHELD.to_string());
    }
    let name: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT person.first_name, person.last_name \
             FROM patient JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match name {
        Some((first, last)) => display_name(&first, &last),
        None => patient_id.to_string(),
    })
}

fn matches_period(written_on: NaiveDate, period: Option<&Period>) -> bool {
    match period {
        None => true,
        Some(period) => written_on >= period.from && written_on <= period.to,
    }
}

fn in_scope(
    row: &LoadedPrescription,
    held: &BTreeSet<String>,
    request: &ReportRequest,
    period: Option<&Period>,
) -> bool {
    held.contains(&row.office_id)
        && request
            .office_id
            .as_deref()
            .is_none_or(|wanted| row.office_id == wanted)
        && request
            .provider_id
            .as_deref()
            .is_none_or(|wanted| row.prescriber_provider_id == wanted)
        && request
            .patient_id
            .as_deref()
            .is_none_or(|wanted| row.patient_id == wanted)
        && matches_period(row.written_on, period)
}

fn run(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let period = request.resolve_period(db, DEF.default_period)?;
    let loaded = load_prescriptions(db)?;
    let annotations = load_annotations(db)?;
    let mut rows = Vec::new();
    for item in loaded {
        if !in_scope(&item, held, request, period.as_ref()) {
            continue;
        }
        let may_view = PatientSight::of(db, reader.user_id, &item.patient_id)?
            .holds(db, Permission::PatientView)?;
        let patient = if may_view {
            display_name(&item.patient_first, &item.patient_last)
        } else {
            WITHHELD.to_string()
        };
        rows.push(Row {
            key: item.id.clone(),
            cells: vec![
                Cell::Text(date_text(item.written_on)),
                Cell::Text(item.prescriber_name.clone()),
                Cell::Text(patient),
                Cell::Text(format!("{} {}", item.drug_name, item.strength)),
                Cell::Text(item.quantity.clone()),
                Cell::Text(controlled_label(item.dea_schedule.as_deref())),
                safety_cell(&item),
                annotations_cell(annotations.get(&item.id)),
            ],
            drill: None,
            patient_id: Some(item.patient_id),
        });
    }
    let mut filters = Vec::new();
    if let Some(provider_id) = request.provider_id.as_deref() {
        let label = provider_name(db, provider_id)?.unwrap_or_else(|| provider_id.to_string());
        filters.push(AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label,
        });
    }
    if let Some(patient_id) = request.patient_id.as_deref() {
        let label = patient_label(db, reader, patient_id)?;
        filters.push(AppliedFilter {
            name: Filter::Patient.name().to_string(),
            value: patient_id.to_string(),
            label,
        });
    }
    Ok(Report {
        name: DEF.name.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: request.office_id.clone(),
        filters,
        columns: columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
