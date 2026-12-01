use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, StreamType};
use crate::chart_state::{
    self, ChartState, Layer, LayerKind, LayerSubject, Legend, Presence, RegionState, Surface,
    ToothState,
};
use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, ReadOutcome, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, instant_text};
use crate::db::Db;
use crate::history::{self, MedicalHistoryAcknowledgment};
use crate::local_time::{self, ZoneError};
use crate::notes::{self, ChartNote};
use crate::patients;
use crate::permissions::{Access, Permission};

const PULL_RECORD_BUNDLE: &str = "pull_record_bundle";
const PATIENT_TABLE: &str = "patient";
const OFFICE_CHART_ROLE: &str = "office";
const COMPLETED_STATUS: &str = "completed";
const REGISTERED_STATUS: &str = "registered";
const EXPORT_ACTION: &str = "export_report";
const SUCCESS_OUTCOME: &str = "success";
const VIEW_KIND: &str = "view";
const EDIT_KIND: &str = "edit";
const EXPORT_KIND: &str = "export";

const VIEW_AUDIT: Access = Access {
    permission: Permission::SecurityAuditView,
    office_id: None,
};
const VIEW_PATIENT: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const VIEW_CLAIM: Access = Access {
    permission: Permission::ClaimView,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordBundleError {
    BlankReason,
    UnknownPatient,
    UnknownProcedure,
    ProcedureOnAnotherPatient,
    Zone(String),
    Clinical(String),
    Database(String),
}

impl From<rusqlite::Error> for RecordBundleError {
    fn from(failure: rusqlite::Error) -> Self {
        RecordBundleError::Database(failure.to_string())
    }
}

impl From<ZoneError> for RecordBundleError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(error) => RecordBundleError::Database(error.to_string()),
            other => RecordBundleError::Zone(format!("{other:?}")),
        }
    }
}

impl From<ClinicalError> for RecordBundleError {
    fn from(failure: ClinicalError) -> Self {
        match failure {
            ClinicalError::Database(error) => RecordBundleError::Database(error.to_string()),
            ClinicalError::Zone(error) => RecordBundleError::from(error),
            other => RecordBundleError::Clinical(format!("{other:?}")),
        }
    }
}

impl From<RecordBundleError> for CommandError {
    fn from(failure: RecordBundleError) -> Self {
        match failure {
            RecordBundleError::Database(message) => {
                CommandError::Database(rusqlite::Error::InvalidParameterName(message))
            }
            other => CommandError::RecordBundle(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleProcedure {
    pub id: String,
    pub code: String,
    pub description: String,
    pub service_date: NaiveDate,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub provider_name: String,
    pub office_id: String,
    pub fee_cents: Option<i64>,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleToothLayer {
    pub kind: String,
    pub legend: String,
    pub label: Option<String>,
    pub surfaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleToothState {
    pub tooth: String,
    pub presence: String,
    pub layers: Vec<BundleToothLayer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRegionState {
    pub region_kind: String,
    pub region: Option<String>,
    pub layers: Vec<BundleToothLayer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleChartState {
    pub as_of: NaiveDate,
    pub teeth: Vec<BundleToothState>,
    pub regions: Vec<BundleRegionState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRadiograph {
    pub id: String,
    pub kind: String,
    pub media_type: String,
    pub relative_path: String,
    pub checksum: String,
    pub teeth: Vec<String>,
    pub procedure_id: Option<String>,
    pub provider_name: Option<String>,
    pub acquired_on: Option<NaiveDate>,
    pub registered_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleConsent {
    pub id: String,
    pub form_type: String,
    pub status: String,
    pub document_id: Option<String>,
    pub signer_name: Option<String>,
    pub signer_person_id: Option<String>,
    pub refusal_reason: Option<String>,
    pub refusal_note: Option<String>,
    pub signed_on: NaiveDate,
    pub filed_at: String,
    pub filed_by_name: String,
    pub filed_from: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleClaimLine {
    pub line_number: i64,
    pub procedure_id: String,
    pub code: String,
    pub service_date: NaiveDate,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider_name: String,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub payer_allowed_cents: Option<i64>,
    pub paid_cents: i64,
    pub write_off_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleClaim {
    pub claim_id: String,
    pub status: String,
    pub carrier: String,
    pub plan: String,
    pub submitted_at: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub lines: Vec<BundleClaimLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleAuditEntry {
    pub key: String,
    pub occurred_at: String,
    pub occurred_at_local: String,
    pub user_id: String,
    pub user_name: String,
    pub kind: String,
    pub action: String,
    pub target_table: String,
    pub target_id: String,
    pub outcome: String,
    pub permission: Option<String>,
    pub reason: Option<String>,
    pub field: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordBundle {
    pub patient_id: String,
    pub patient_name: String,
    pub chart_id: String,
    pub chart_number: Option<String>,
    pub procedure_id: Option<String>,
    pub as_of: NaiveDate,
    pub reason: String,
    pub pulled_by_user_id: String,
    pub pulled_by_name: String,
    pub pulled_at: String,
    pub procedures: Vec<BundleProcedure>,
    pub chart_state: BundleChartState,
    pub notes: Vec<ChartNote>,
    pub radiographs: Vec<BundleRadiograph>,
    pub consents: Vec<BundleConsent>,
    pub acknowledgments: Vec<MedicalHistoryAcknowledgment>,
    pub claims: Vec<BundleClaim>,
    pub audit_trail: Vec<BundleAuditEntry>,
}

struct PatientSubject {
    patient_name: String,
    home_office_id: String,
    chart_id: String,
    chart_number: Option<String>,
}

struct FocusedProcedure {
    id: String,
    service_date: NaiveDate,
    tooth: Option<String>,
}

pub fn pull_record_bundle(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    procedure_id: Option<&str>,
    reason: &str,
) -> Result<RecordBundle, CommandError> {
    let target = ReadTarget::Scope {
        table: PATIENT_TABLE,
        id: patient_id,
    };
    commands::authorize_read(db, reader, PULL_RECORD_BUNDLE, VIEW_AUDIT, target)?;
    commands::authorize_read(db, reader, PULL_RECORD_BUNDLE, VIEW_PATIENT, target)?;
    commands::authorize_read(db, reader, PULL_RECORD_BUNDLE, VIEW_CLAIM, target)?;
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(RecordBundleError::BlankReason.into());
    }
    db.in_transaction(|db| load_bundle(db, reader, patient_id, procedure_id, reason))
}

fn load_bundle(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    procedure_id: Option<&str>,
    reason: &str,
) -> Result<RecordBundle, CommandError> {
    let subject = patient_subject(db, patient_id)?.ok_or(RecordBundleError::UnknownPatient)?;
    let focused = match procedure_id {
        Some(id) => Some(resolve_procedure(db, &subject.chart_id, id)?),
        None => None,
    };
    let as_of = match &focused {
        Some(proc_info) => proc_info.service_date,
        None => {
            local_time::local_today(db, &subject.home_office_id).map_err(RecordBundleError::from)?
        }
    };
    commands::audit_read_with_reason(
        db,
        reader.user_id,
        PULL_RECORD_BUNDLE,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        ReadOutcome::Success,
        Some(reason),
    )?;
    let pulled_at = instant_text(db.now_utc());
    let pulled_by_name = user_name(db, reader.user_id)?;
    let procedures = load_procedures(db, &subject.chart_id, procedure_id)?;
    let state = chart_state::computed_chart_state(db, &subject.chart_id, as_of, None)
        .map_err(RecordBundleError::from)?;
    let bundle_state = summarize_chart_state(&state);
    let all_notes =
        notes::notes_on_chart(db, &subject.chart_id).map_err(RecordBundleError::from)?;
    let filtered_notes = filter_notes(db, &subject.home_office_id, all_notes, focused.as_ref())?;
    let radiographs = load_radiographs(db, &subject.chart_id, focused.as_ref())?;
    let consents = load_consents(db, patient_id)?;
    let acknowledgments = history::acknowledgments_on_chart(db, &subject.chart_id)?;
    let claims = load_claims(db, &subject.chart_id, procedure_id)?;
    let audit_trail = load_audit_trail(db, patient_id)?;
    Ok(RecordBundle {
        patient_id: patient_id.to_string(),
        patient_name: subject.patient_name,
        chart_id: subject.chart_id,
        chart_number: subject.chart_number,
        procedure_id: procedure_id.map(str::to_string),
        as_of,
        reason: reason.to_string(),
        pulled_by_user_id: reader.user_id.to_string(),
        pulled_by_name,
        pulled_at,
        procedures,
        chart_state: bundle_state,
        notes: filtered_notes,
        radiographs,
        consents,
        acknowledgments,
        claims,
        audit_trail,
    })
}

fn patient_subject(db: &Db, patient_id: &str) -> rusqlite::Result<Option<PatientSubject>> {
    let row: Option<(String, String, String)> = db
        .conn()
        .query_row(
            "SELECT person.first_name || ' ' || person.last_name, patient.home_office_id, chart.id \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = ?2 \
             WHERE patient.id = ?1 \
             LIMIT 1",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match row {
        Some((patient_name, home_office_id, chart_id)) => Ok(Some(PatientSubject {
            patient_name,
            home_office_id,
            chart_id,
            chart_number: patients::first_chart_number(db, patient_id)?,
        })),
        None => Ok(None),
    }
}

fn resolve_procedure(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
) -> Result<FocusedProcedure, RecordBundleError> {
    let row: Option<(String, SqlDate, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT proc.chart_id, proc.service_date, target.tooth \
             FROM procedure proc \
             LEFT JOIN anatomical_target target ON target.procedure_id = proc.id \
             WHERE proc.id = ?1 \
             LIMIT 1",
            [procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((owner_chart_id, service_date, tooth)) = row else {
        return Err(RecordBundleError::UnknownProcedure);
    };
    if owner_chart_id != chart_id {
        return Err(RecordBundleError::ProcedureOnAnotherPatient);
    }
    Ok(FocusedProcedure {
        id: procedure_id.to_string(),
        service_date: service_date.0,
        tooth,
    })
}

fn user_name(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(name.unwrap_or_else(|| user_id.to_string()))
}

fn load_procedures(
    db: &Db,
    chart_id: &str,
    selected_id: Option<&str>,
) -> rusqlite::Result<Vec<BundleProcedure>> {
    let mut statement = db.conn().prepare(
        "SELECT proc.id, code.code, \
                COALESCE((SELECT rev.description FROM procedurecode_revision rev \
                          WHERE rev.procedure_code_id = proc.procedure_code_id \
                            AND rev.effective_from <= proc.service_date \
                          ORDER BY rev.effective_from DESC LIMIT 1), code.code), \
                proc.service_date, target.tooth, target.surfaces, target.region_kind, \
                target.region, provider.name, proc.office_id, proc.fee_cents \
         FROM procedure proc \
         JOIN procedurecode code ON code.id = proc.procedure_code_id \
         JOIN provider ON provider.id = proc.provider_id \
         LEFT JOIN anatomical_target target ON target.procedure_id = proc.id \
         WHERE proc.chart_id = ?1 AND proc.status = ?2 \
         ORDER BY proc.service_date DESC, proc.id DESC",
    )?;
    statement
        .query_map(params![chart_id, COMPLETED_STATUS], |row| {
            let id: String = row.get(0)?;
            let service_date: SqlDate = row.get(3)?;
            Ok(BundleProcedure {
                selected: selected_id == Some(id.as_str()),
                id,
                code: row.get(1)?,
                description: row.get(2)?,
                service_date: service_date.0,
                tooth: row.get(4)?,
                surfaces: row.get(5)?,
                region_kind: row.get(6)?,
                region: row.get(7)?,
                provider_name: row.get(8)?,
                office_id: row.get(9)?,
                fee_cents: row.get(10)?,
            })
        })?
        .collect()
}

fn summarize_chart_state(state: &ChartState) -> BundleChartState {
    let teeth = state
        .teeth
        .iter()
        .filter(|tooth| tooth_is_notable(tooth, state.show_primary_teeth))
        .map(summarize_tooth)
        .collect();
    let regions = state.regions.iter().map(summarize_region).collect();
    BundleChartState {
        as_of: state.as_of,
        teeth,
        regions,
    }
}

fn tooth_is_notable(tooth: &ToothState, show_primary: bool) -> bool {
    let has_layers = !tooth.layers.is_empty() || tooth.surfaces.iter().any(|slot| !slot.is_empty());
    if has_layers {
        return true;
    }
    let is_primary = tooth.tooth.chars().all(|ch| ch.is_ascii_alphabetic());
    if is_primary && !show_primary {
        return false;
    }
    tooth.presence_set_by.is_some()
}

fn summarize_tooth(tooth: &ToothState) -> BundleToothState {
    let mut layers: Vec<BundleToothLayer> = tooth
        .layers
        .iter()
        .map(|layer| summarize_layer(layer, Vec::new()))
        .collect();
    for (index, slot) in tooth.surfaces.iter().enumerate() {
        let surface = surface_letter(Surface::ALL[index]);
        for layer in slot {
            layers.push(summarize_layer(layer, vec![surface.to_string()]));
        }
    }
    BundleToothState {
        tooth: tooth.tooth.clone(),
        presence: presence_label(tooth.presence),
        layers,
    }
}

fn summarize_region(region: &RegionState) -> BundleRegionState {
    BundleRegionState {
        region_kind: region.region_kind.clone(),
        region: region.region.clone(),
        layers: region
            .layers
            .iter()
            .map(|layer| summarize_layer(layer, Vec::new()))
            .collect(),
    }
}

fn summarize_layer(layer: &Layer, surfaces: Vec<String>) -> BundleToothLayer {
    let label = layer.label.clone().or_else(|| {
        layer.subject.as_ref().map(|subject| match subject {
            LayerSubject::ProcedureCode { code, description } => format!("{code} · {description}"),
            LayerSubject::FindingType(finding) => format!("{finding:?}"),
        })
    });
    BundleToothLayer {
        kind: layer_kind_label(layer.kind).to_string(),
        legend: legend_label(layer.legend).to_string(),
        label,
        surfaces,
    }
}

fn presence_label(presence: Presence) -> String {
    match presence {
        Presence::Erupted => "erupted".to_string(),
        Presence::Unerupted { impacted: true } => "impacted".to_string(),
        Presence::Unerupted { impacted: false } => "unerupted".to_string(),
        Presence::Missing { reason: Some(why) } => format!("missing ({why:?})").to_lowercase(),
        Presence::Missing { reason: None } => "missing".to_string(),
        Presence::Implant => "implant".to_string(),
        Presence::Pontic => "pontic".to_string(),
    }
}

fn legend_label(legend: Legend) -> &'static str {
    match legend {
        Legend::Existing => "existing",
        Legend::Completed => "completed",
        Legend::Condition => "condition",
        Legend::Planned => "planned",
    }
}

fn layer_kind_label(kind: LayerKind) -> &'static str {
    match kind {
        LayerKind::Restoration => "restoration",
        LayerKind::Sealant => "sealant",
        LayerKind::Crown => "crown",
        LayerKind::Veneer => "veneer",
        LayerKind::RootCanal => "root_canal",
        LayerKind::PostCore => "post_core",
        LayerKind::BridgeRetainer => "bridge_retainer",
        LayerKind::Pontic => "pontic",
        LayerKind::Implant => "implant",
        LayerKind::Extraction => "extraction",
        LayerKind::Caries => "caries",
        LayerKind::DefectiveRestoration => "defective_restoration",
        LayerKind::Fracture => "fracture",
        LayerKind::PeriapicalLesion => "periapical_lesion",
        LayerKind::ExistingOther => "existing_other",
        LayerKind::ConditionOther => "condition_other",
        LayerKind::DentureFull => "denture_full",
        LayerKind::DenturePartial => "denture_partial",
        LayerKind::RegionWork => "region_work",
    }
}

fn surface_letter(surface: Surface) -> &'static str {
    match surface {
        Surface::Mesial => "M",
        Surface::OcclusalIncisal => "O",
        Surface::Distal => "D",
        Surface::BuccalFacial => "B",
        Surface::Lingual => "L",
    }
}

fn filter_notes(
    db: &Db,
    office_id: &str,
    notes: Vec<ChartNote>,
    focused: Option<&FocusedProcedure>,
) -> Result<Vec<ChartNote>, RecordBundleError> {
    let Some(proc_info) = focused else {
        return Ok(notes);
    };
    let mut kept = Vec::new();
    for note in notes {
        let matches_proc = note.procedure_ids.iter().any(|id| id == &proc_info.id);
        let matches_tooth = proc_info
            .tooth
            .as_deref()
            .is_some_and(|tooth| note.teeth.iter().any(|listed| listed == tooth));
        let matches_day = crate::dates::parse_instant(&note.recorded_at)
            .and_then(|instant| local_time::local_date_at(db, office_id, instant).ok())
            .is_some_and(|day| day == proc_info.service_date);
        let untagged = note.teeth.is_empty() && note.procedure_ids.is_empty();
        if matches_proc || matches_tooth || matches_day || untagged {
            kept.push(note);
        }
    }
    Ok(kept)
}

fn load_radiographs(
    db: &Db,
    chart_id: &str,
    focused: Option<&FocusedProcedure>,
) -> rusqlite::Result<Vec<BundleRadiograph>> {
    let created = chart_events::creating_event_join("created", StreamType::Document, "document.id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT document.id, document.kind, document.media_type, document.relative_path, \
                document.checksum, document.teeth, document.procedure_id, provider.name, \
                document.acquired_on, created.recorded_at \
         FROM document {created} \
         LEFT JOIN provider ON provider.id = document.provider_id \
         WHERE document.chart_id = ?1 \
           AND document.status = ?2 \
           AND document.kind IN ('radiograph', 'photo', 'scan') \
         ORDER BY created.position DESC"
    ))?;
    let rows = statement
        .query_map(params![chart_id, REGISTERED_STATUS], |row| {
            let acquired_on: Option<SqlDate> = row.get(8)?;
            let registered_at: SqlInstant = row.get(9)?;
            Ok((
                BundleRadiograph {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    media_type: row.get(2)?,
                    relative_path: row.get(3)?,
                    checksum: row.get(4)?,
                    teeth: Vec::new(),
                    procedure_id: row.get(6)?,
                    provider_name: row.get(7)?,
                    acquired_on: acquired_on.map(|day| day.0),
                    registered_at: instant_text(registered_at.0),
                },
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut result = Vec::new();
    for (mut doc, teeth_json) in rows {
        doc.teeth = json_string_array(db, &teeth_json)?;
        if let Some(proc_info) = focused {
            let matches_proc = doc.procedure_id.as_deref() == Some(proc_info.id.as_str());
            let matches_tooth = proc_info
                .tooth
                .as_deref()
                .is_some_and(|tooth| doc.teeth.iter().any(|listed| listed == tooth));
            let untagged = doc.procedure_id.is_none() && doc.teeth.is_empty();
            if !(matches_proc || matches_tooth || untagged) {
                continue;
            }
        }
        result.push(doc);
    }
    Ok(result)
}

fn json_string_array(db: &Db, json_text: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT value FROM json_each(?1) ORDER BY key")?;
    statement
        .query_map([json_text], |row| row.get(0))?
        .collect()
}

fn load_consents(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<BundleConsent>> {
    let mut statement = db.conn().prepare(
        "SELECT sig.id, sig.form_type, sig.status, sig.document_id, sig.signer_name, \
                sig.signer_person_id, sig.refusal_reason, sig.refusal_note, sig.signed_on, \
                sig.filed_at, user.name, sig.filed_from \
         FROM form_signature sig \
         JOIN user ON user.id = sig.filed_by \
         WHERE sig.patient_id = ?1 \
         ORDER BY sig.position DESC",
    )?;
    statement
        .query_map([patient_id], |row| {
            let signed_on: SqlDate = row.get(8)?;
            let filed_at: SqlInstant = row.get(9)?;
            Ok(BundleConsent {
                id: row.get(0)?,
                form_type: row.get(1)?,
                status: row.get(2)?,
                document_id: row.get(3)?,
                signer_name: row.get(4)?,
                signer_person_id: row.get(5)?,
                refusal_reason: row.get(6)?,
                refusal_note: row.get(7)?,
                signed_on: signed_on.0,
                filed_at: instant_text(filed_at.0),
                filed_by_name: row.get(10)?,
                filed_from: row.get(11)?,
            })
        })?
        .collect()
}

fn load_claims(
    db: &Db,
    chart_id: &str,
    procedure_id: Option<&str>,
) -> rusqlite::Result<Vec<BundleClaim>> {
    let mut statement = db.conn().prepare(
        "SELECT claim.id, claim.status, carrier.name, plan.name, claim.submitted_at, \
                claim.fee_cents \
         FROM claim \
         JOIN carrier ON carrier.id = claim.carrier_id \
         JOIN insurance_plan plan ON plan.id = claim.insurance_plan_id \
         WHERE claim.chart_id = ?1 \
           AND (?2 IS NULL OR EXISTS ( \
                 SELECT 1 FROM claim_line line \
                 WHERE line.claim_id = claim.id AND line.procedure_id = ?2)) \
         ORDER BY claim.id DESC",
    )?;
    let headers = statement
        .query_map(params![chart_id, procedure_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut claims = Vec::with_capacity(headers.len());
    for (claim_id, status, carrier, plan, submitted_at, fee_cents) in headers {
        let lines = load_claim_lines(db, &claim_id)?;
        let allowed_cents = lines.iter().map(|line| line.allowed_cents).sum();
        claims.push(BundleClaim {
            claim_id,
            status,
            carrier,
            plan,
            submitted_at,
            fee_cents,
            allowed_cents,
            lines,
        });
    }
    Ok(claims)
}

fn load_claim_lines(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<BundleClaimLine>> {
    let mut statement = db.conn().prepare(
        "SELECT line.line_number, line.procedure_id, code.code, proc.service_date, \
                target.tooth, target.surfaces, provider.name, line.fee_cents, \
                line.allowed_cents, line.payer_allowed_cents, line.paid_cents, \
                line.write_off_cents, line.patient_cents, line.open_cents \
         FROM claim_line line \
         JOIN procedure proc ON proc.id = line.procedure_id \
         JOIN procedurecode code ON code.id = line.procedure_code_id \
         JOIN provider ON provider.id = proc.provider_id \
         LEFT JOIN anatomical_target target ON target.procedure_id = proc.id \
         WHERE line.claim_id = ?1 \
         ORDER BY line.line_number",
    )?;
    statement
        .query_map([claim_id], |row| {
            let service_date: SqlDate = row.get(3)?;
            Ok(BundleClaimLine {
                line_number: row.get(0)?,
                procedure_id: row.get(1)?,
                code: row.get(2)?,
                service_date: service_date.0,
                tooth: row.get(4)?,
                surfaces: row.get(5)?,
                provider_name: row.get(6)?,
                fee_cents: row.get(7)?,
                allowed_cents: row.get(8)?,
                payer_allowed_cents: row.get(9)?,
                paid_cents: row.get(10)?,
                write_off_cents: row.get(11)?,
                patient_cents: row.get(12)?,
                open_cents: row.get(13)?,
            })
        })?
        .collect()
}

struct RawAuditRow {
    key: String,
    at: NaiveDateTime,
    user_id: String,
    user_name: String,
    kind: &'static str,
    action: String,
    target_table: String,
    target_id: String,
    outcome: String,
    permission: Option<String>,
    reason: Option<String>,
    field: Option<String>,
    before: Option<String>,
    after: Option<String>,
}

fn load_audit_trail(db: &Db, patient_id: &str) -> Result<Vec<BundleAuditEntry>, RecordBundleError> {
    let events = load_audit_events(db, patient_id)?;
    let exports = load_report_exports(db, patient_id)?;
    let merged = newest_first(events, exports);
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    Ok(merged
        .into_iter()
        .map(|entry| BundleAuditEntry {
            key: entry.key,
            occurred_at: instant_text(entry.at),
            occurred_at_local: zone
                .from_utc_datetime(&entry.at)
                .naive_local()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
            user_id: entry.user_id,
            user_name: entry.user_name,
            kind: entry.kind.to_string(),
            action: entry.action,
            target_table: entry.target_table,
            target_id: entry.target_id,
            outcome: entry.outcome,
            permission: entry.permission,
            reason: entry.reason,
            field: entry.field,
            before: entry.before,
            after: entry.after,
        })
        .collect())
}

fn load_audit_events(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<RawAuditRow>> {
    let mut statement = db.conn().prepare(
        "SELECT audit_event.id, audit_event.occurred_at, audit_event.user_id, user.name, \
                audit_event.command_id, audit_event.action, audit_event.target_table, \
                audit_event.target_id, audit_event.outcome, audit_event.permission, \
                audit_event.reason, audit_change.position, audit_change.field, \
                audit_change.prior_value, audit_change.new_value \
         FROM audit_event \
         JOIN user ON user.id = audit_event.user_id \
         LEFT JOIN audit_change ON audit_change.command_id = audit_event.command_id \
         WHERE audit_event.patient_id = ?1 \
         ORDER BY audit_event.position DESC, audit_change.position",
    )?;
    statement
        .query_map([patient_id], |row| {
            let id: String = row.get(0)?;
            let command_id: Option<String> = row.get(4)?;
            let change_pos: Option<i64> = row.get(11)?;
            Ok(RawAuditRow {
                key: match change_pos {
                    Some(position) => format!("{id}.{position}"),
                    None => id,
                },
                at: row.get::<_, SqlInstant>(1)?.0,
                user_id: row.get(2)?,
                user_name: row.get(3)?,
                kind: if command_id.is_some() {
                    EDIT_KIND
                } else {
                    VIEW_KIND
                },
                action: row.get(5)?,
                target_table: row.get(6)?,
                target_id: row.get(7)?,
                outcome: row.get(8)?,
                permission: row.get(9)?,
                reason: row.get(10)?,
                field: row.get(12)?,
                before: row.get(13)?,
                after: row.get(14)?,
            })
        })?
        .collect()
}

fn load_report_exports(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<RawAuditRow>> {
    let mut statement = db.conn().prepare(
        "SELECT report_export.id, report_export.occurred_at, report_export.user_id, user.name, \
                report_export.report, report_export.row_count \
         FROM report_export \
         JOIN user ON user.id = report_export.user_id \
         WHERE report_export.patient_id = ?1 \
         ORDER BY report_export.position DESC",
    )?;
    statement
        .query_map([patient_id], |row| {
            let id: String = row.get(0)?;
            let report: String = row.get(4)?;
            let row_count: i64 = row.get(5)?;
            Ok(RawAuditRow {
                key: id.clone(),
                at: row.get::<_, SqlInstant>(1)?.0,
                user_id: row.get(2)?,
                user_name: row.get(3)?,
                kind: EXPORT_KIND,
                action: EXPORT_ACTION.to_string(),
                target_table: report,
                target_id: id,
                outcome: SUCCESS_OUTCOME.to_string(),
                permission: None,
                reason: None,
                field: None,
                before: None,
                after: Some(format!(
                    "{row_count} {}",
                    if row_count == 1 { "row" } else { "rows" }
                )),
            })
        })?
        .collect()
}

fn newest_first(events: Vec<RawAuditRow>, exports: Vec<RawAuditRow>) -> Vec<RawAuditRow> {
    let mut merged = Vec::with_capacity(events.len() + exports.len());
    let mut events = events.into_iter().peekable();
    let mut exports = exports.into_iter().peekable();
    while let Some(next) = match (events.peek(), exports.peek()) {
        (Some(event), Some(export)) if export.at > event.at => exports.next(),
        (Some(_), _) => events.next(),
        (None, _) => exports.next(),
    } {
        merged.push(next);
    }
    merged
}
