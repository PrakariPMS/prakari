use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::chart_events::{self, StreamType};
use prakari::chart_state::{
    self, ChartEntryRef, ChartEntryStream, ChartState, ChartStop, EntryId, Layer, LayerKind,
    LayerSubject, Legend, PlanView, Presence, SelectedPlan, Surface, ToothState,
};
use prakari::claims::{self, NewClaim};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, FindingRecording,
    ProcedureCompletion, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream, RevisedFinding, RevisedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::db::Clock;
use prakari::finding_types::{AlloyGrade, Material, MissingReason};
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use rusqlite::params;

const AUDIT_TABLE: &str = "audit_event";
const RESTORATION_CODE: &str = "01JA0000000000000000000301";
const CROWN_CODE: &str = "01JA0000000000000000000302";
const EXTRACTION_CODE: &str = "01JA0000000000000000000303";
const IMPLANT_CODE: &str = "01JA0000000000000000000304";
const PONTIC_CODE: &str = "01JA0000000000000000000305";
const NO_EFFECT_CODE: &str = "01JA0000000000000000000306";
const BRIDGE_RETAINER_CODE: &str = "01JA0000000000000000000307";
const LATER_RESTORATION_CODE: &str = "01JA0000000000000000000308";
const UNIVERSAL: &str = "universal";
const COLLEAGUE: &str = "01JA0000000000000000000198";
const HYGIENIST_COLLEAGUE: &str = "01JA0000000000000000000199";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FE";

fn charting() -> Books {
    let books = books();
    for (id, code, effect) in [
        (RESTORATION_CODE, "T3001", Some("restoration")),
        (CROWN_CODE, "T3002", Some("crown")),
        (EXTRACTION_CODE, "T3003", Some("extraction")),
        (IMPLANT_CODE, "T3004", Some("implant")),
        (PONTIC_CODE, "T3005", Some("pontic")),
        (NO_EFFECT_CODE, "T3006", None),
        (BRIDGE_RETAINER_CODE, "T3007", Some("bridge_retainer")),
    ] {
        execute(
            &books.db,
            "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
             VALUES (?1, ?2, ?3, ?4)",
            params![id, PRAKARI_PRACTICE, code, effect],
        );
        insert_code_editions(&books.db, id, code);
    }
    books
}

fn clock_minutes_later(minutes: u32) -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, minutes, 0)
            .unwrap(),
    )
}

fn clock_on_day_after(day: NaiveDate) -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .from_local_datetime(&day.succ_opt().unwrap().and_hms_opt(20, 0, 0).unwrap())
            .unwrap(),
    )
}

fn tooth(number: &'static str, surfaces: Option<&'static str>) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: Some(number),
        surfaces,
        region_kind: None,
        region: None,
    }
}

fn region(kind: &'static str, name: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some(kind),
        region: Some(name),
    }
}

fn completion<'a>(
    books: &'a Books,
    code: &'a str,
    target: AnatomicalTargetInput<'a>,
    on: &str,
    plan_item_id: Option<&'a str>,
) -> CompletedProcedure<'a> {
    CompletedProcedure {
        chart_id: &books.chart_id,
        procedure_code_id: code,
        service_date: date(on),
        provider_id: PRAKARI_PROVIDER,
        office_id: PRAKARI_OFFICE,
        target,
        plan_item_id,
        material: None,
        alloy: None,
        missing_tooth_override: None,
        appointment_id: None,
    }
}

fn complete(
    books: &Books,
    key: &str,
    code: &str,
    target: AnatomicalTargetInput,
    on: &str,
) -> ProcedureCompletion {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &completion(books, code, target, on, None),
    )
    .unwrap()
}

fn finding<'a>(
    books: &'a Books,
    finding_type: &'a str,
    target: AnatomicalTargetInput<'a>,
    on: &str,
) -> RecordedFinding<'a> {
    RecordedFinding {
        chart_id: &books.chart_id,
        finding_type,
        observed_on: date(on),
        target: Some(target),
        material: None,
        alloy: None,
        label: None,
        missing_reason: None,
        missing_tooth_override: None,
    }
}

fn record(books: &Books, key: &str, finding: &RecordedFinding) -> FindingRecording {
    clinical::record_finding(&books.db, &request(key, key), finding).unwrap()
}

fn record_id(books: &Books, key: &str, finding: &RecordedFinding) -> String {
    record(books, key, finding).finding_id
}

fn state(books: &Books, as_of: &str) -> ChartState {
    chart_state::chart_state(&books.db, &READER, &books.chart_id, date(as_of), None).unwrap()
}

fn today_with_plan(books: &Books, version_id: &str) -> ChartState {
    plan_view(books, version_id, PlanView::Current).unwrap()
}

fn selected(version_id: &str, view: PlanView) -> Option<SelectedPlan<'_>> {
    Some(SelectedPlan { version_id, view })
}

fn plan_view(books: &Books, version_id: &str, view: PlanView) -> Result<ChartState, ClinicalError> {
    let today = building_today(&books.db);
    chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        today,
        selected(version_id, view),
    )
    .map_err(|failure| match failure {
        CommandError::Clinical(refusal) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    })
}

fn today_text(books: &Books) -> String {
    building_today(&books.db).format("%Y-%m-%d").to_string()
}

fn tooth_of<'a>(state: &'a ChartState, designation: &str) -> &'a ToothState {
    state.tooth(designation).unwrap()
}

fn layer(kind: LayerKind, legend: Legend, source: EntryId) -> Layer {
    Layer {
        kind,
        legend,
        material: None,
        alloy: None,
        label: None,
        source,
        visit: None,
        subject: None,
        referred: false,
    }
}

fn planned(kind: LayerKind, item_id: &str, visit: i64) -> Layer {
    Layer {
        visit: Some(visit),
        ..layer(
            kind,
            Legend::Planned,
            EntryId::PlanItem(item_id.to_string()),
        )
    }
}

fn procedure(id: &str) -> EntryId {
    EntryId::Procedure(id.to_string())
}

fn found(id: &str) -> EntryId {
    EntryId::Finding(id.to_string())
}

fn is_blank(tooth: &ToothState) -> bool {
    tooth.layers.is_empty() && tooth.surfaces.iter().all(Vec::is_empty)
}

fn save_plan(books: &Books, key: &str, items: &[PlannedItem]) -> String {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items,
        },
    )
    .unwrap()
    .version_id
}

fn items_of(books: &Books, version_id: &str) -> Vec<String> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY phase, id")
        .unwrap();
    statement
        .query_map([version_id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

fn item_for_code(books: &Books, version_id: &str, code: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1 AND procedure_code_id = ?2",
            [version_id, code],
            |row| row.get(0),
        )
        .unwrap()
}

fn creating_command(books: &Books, stream_type: StreamType, stream_id: &str) -> String {
    chart_events::read_stream(&books.db, stream_type, stream_id).unwrap()[0]
        .command_id
        .clone()
}

fn undo(books: &Books, key: &str, command_id: &str) {
    clinical_corrections::undo(
        &books.db,
        &request(key, key),
        command_id,
        "charted by mistake",
    )
    .unwrap();
}

fn set_birth_date(books: &Books, birth_date: &str) {
    execute(
        &books.db,
        "UPDATE person SET birth_date = ?1 WHERE id = ?2",
        [birth_date, &books.person_id],
    );
}

fn missing_finding<'a>(
    books: &'a Books,
    number: &'static str,
    on: &str,
    reason: MissingReason,
) -> RecordedFinding<'a> {
    RecordedFinding {
        missing_reason: Some(reason),
        ..finding(books, "missing", tooth(number, None), on)
    }
}

#[test]
fn a_restoration_after_caries_on_the_same_surface_shows_restored_and_clears_the_caries() {
    let books = charting();
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-01-05"),
    );
    let restoration = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("MO")),
        "2026-02-01",
    )
    .procedure_id;
    let before = state(&books, "2026-01-31");
    assert_eq!(
        tooth_of(&before, "14").surface(Surface::OcclusalIncisal),
        [layer(LayerKind::Caries, Legend::Condition, found(&caries))]
    );
    let after = state(&books, "2026-02-01");
    let restored = [layer(
        LayerKind::Restoration,
        Legend::Completed,
        procedure(&restoration),
    )];
    let fourteen = tooth_of(&after, "14");
    assert_eq!(fourteen.surface(Surface::OcclusalIncisal), restored);
    assert_eq!(fourteen.surface(Surface::Mesial), restored);
    assert!(fourteen.surface(Surface::Distal).is_empty());
    assert!(fourteen.layers.is_empty());
}

#[test]
fn extraction_then_implant_then_crown_change_the_tooth_by_service_date() {
    let books = charting();
    let extraction = complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("30", None),
        "2026-01-10",
    )
    .procedure_id;
    let implant = complete(
        &books,
        "implant",
        IMPLANT_CODE,
        tooth("30", None),
        "2026-04-10",
    )
    .procedure_id;
    let crown = complete(&books, "crown", CROWN_CODE, tooth("30", None), "2026-08-10").procedure_id;

    let before_extraction = state(&books, "2026-01-09");
    assert_eq!(
        tooth_of(&before_extraction, "30").presence,
        Presence::Erupted
    );
    assert_eq!(tooth_of(&before_extraction, "30").presence_set_by, None);

    let extracted = state(&books, "2026-01-10");
    assert_eq!(
        tooth_of(&extracted, "30").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        tooth_of(&extracted, "30").presence_set_by,
        Some(procedure(&extraction))
    );

    let implanted = state(&books, "2026-05-01");
    assert_eq!(tooth_of(&implanted, "30").presence, Presence::Implant);
    assert_eq!(
        tooth_of(&implanted, "30").presence_set_by,
        Some(procedure(&implant))
    );
    assert!(is_blank(tooth_of(&implanted, "30")));

    let crowned = state(&books, "2026-09-01");
    assert_eq!(tooth_of(&crowned, "30").presence, Presence::Implant);
    assert_eq!(
        tooth_of(&crowned, "30").layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );
}

#[test]
fn a_code_without_a_chart_effect_paints_nothing_and_is_not_unplaced() {
    let books = charting();
    complete(
        &books,
        "exam-tooth",
        NO_EFFECT_CODE,
        tooth("14", Some("O")),
        "2026-02-01",
    );
    complete(
        &books,
        "exam-mouth",
        NO_EFFECT_CODE,
        whole_mouth(),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert!(today.teeth.iter().all(is_blank));
    assert_eq!(tooth_of(&today, "14").presence, Presence::Erupted);
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_later_finding_on_a_slot_replaces_an_earlier_procedure_mark_of_the_same_kind() {
    let books = charting();
    complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-02-01",
    );
    let gold = record_id(
        &books,
        "gold",
        &RecordedFinding {
            material: Some(Material::Gold),
            ..finding(
                &books,
                "existing_restoration",
                tooth("14", Some("O")),
                "2026-03-01",
            )
        },
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&today, "14").surface(Surface::OcclusalIncisal),
        [Layer {
            material: Some(Material::Gold),
            ..layer(LayerKind::Restoration, Legend::Existing, found(&gold))
        }]
    );
}

#[test]
fn entered_in_error_removes_a_mark_and_revise_moves_it_to_the_new_tooth() {
    let books = charting();
    let crown = complete(&books, "crown", CROWN_CODE, tooth("3", None), "2026-02-01").procedure_id;
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-02-01"),
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&crown),
        "wrong patient",
    )
    .unwrap();
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "revise"),
        &RevisedFinding {
            finding_id: &caries,
            finding_type: "caries",
            observed_on: date("2026-02-01"),
            target: Some(tooth("15", Some("O"))),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            reason: "charted on the wrong tooth",
        },
    )
    .unwrap();
    let today = state(&books, &today_text(&books));
    assert!(is_blank(tooth_of(&today, "3")));
    assert!(is_blank(tooth_of(&today, "14")));
    assert_eq!(
        tooth_of(&today, "15").surface(Surface::OcclusalIncisal),
        [layer(LayerKind::Caries, Legend::Condition, found(&caries))]
    );
}

#[test]
fn a_resolved_finding_shows_before_its_resolved_on_date_and_not_from_that_date() {
    let books = charting();
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("3", Some("O")), "2026-06-01"),
    );
    clinical_corrections::resolve_finding(
        &books.db,
        &request("resolve", "resolve"),
        &caries,
        date("2026-09-01"),
        Some("arrested"),
    )
    .unwrap();
    assert_eq!(
        tooth_of(&state(&books, "2026-08-31"), "3").surface(Surface::OcclusalIncisal),
        [layer(LayerKind::Caries, Legend::Condition, found(&caries))]
    );
    assert!(is_blank(tooth_of(&state(&books, "2026-09-01"), "3")));
    assert!(is_blank(tooth_of(&state(&books, "2026-10-01"), "3")));
}

#[test]
fn undoing_a_missing_finding_restores_the_tooth() {
    let books = charting();
    let missing = record_id(
        &books,
        "missing",
        &missing_finding(&books, "3", "2026-02-01", MissingReason::Extracted),
    );
    let today = today_text(&books);
    assert_eq!(
        tooth_of(&state(&books, &today), "3").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    undo(
        &books,
        "undo",
        &creating_command(&books, StreamType::Finding, &missing),
    );
    let restored = state(&books, &today);
    assert_eq!(tooth_of(&restored, "3").presence, Presence::Erupted);
    assert_eq!(tooth_of(&restored, "3").presence_set_by, None);
}

#[test]
fn a_bridge_pontic_is_a_pontic_and_not_a_missing_tooth() {
    let books = charting();
    record(
        &books,
        "missing",
        &missing_finding(&books, "4", "2025-06-01", MissingReason::Extracted),
    );
    let pontic = complete(
        &books,
        "pontic",
        PONTIC_CODE,
        tooth("4", None),
        "2026-02-01",
    )
    .procedure_id;
    let existing = record_id(
        &books,
        "existing-pontic",
        &finding(&books, "existing_pontic", tooth("5", None), "2026-02-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&today, "4").presence, Presence::Pontic);
    assert_eq!(
        tooth_of(&today, "4").presence_set_by,
        Some(procedure(&pontic))
    );
    assert_eq!(tooth_of(&today, "5").presence, Presence::Pontic);
    assert_eq!(
        tooth_of(&today, "5").presence_set_by,
        Some(found(&existing))
    );
}

#[test]
fn a_referred_plan_item_draws_a_referred_planned_layer_and_its_neighbour_does_not() {
    let books = charting();
    let version = save_plan(
        &books,
        "plan",
        &[
            PlannedItem {
                procedure_code_id: CROWN_CODE,
                phase: 1,
                target: Some(tooth("30", None)),
                material: None,
                alloy: None,
            },
            PlannedItem {
                procedure_code_id: CROWN_CODE,
                phase: 1,
                target: Some(tooth("14", None)),
                material: None,
                alloy: None,
            },
        ],
    );
    let items = items_of(&books, &version);
    let referred_item = items
        .iter()
        .find(|item| {
            tooth_of(&today_with_plan(&books, &version), "30")
                .layers
                .iter()
                .any(|layer| layer.source == EntryId::PlanItem((*item).clone()))
        })
        .unwrap()
        .clone();
    plans::set_plan_item_referred(&books.db, &request("refer", "refer"), &referred_item, true)
        .unwrap();
    let drawn = today_with_plan(&books, &version);
    assert_eq!(
        tooth_of(&drawn, "30").layers,
        [Layer {
            referred: true,
            ..planned(LayerKind::Crown, &referred_item, 1)
        }]
    );
    let other = items.iter().find(|item| **item != referred_item).unwrap();
    assert_eq!(
        tooth_of(&drawn, "14").layers,
        [planned(LayerKind::Crown, other, 1)]
    );
}

#[test]
fn completing_a_referred_plan_item_draws_a_completed_layer_that_is_not_referred() {
    let books = charting();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let item = items_of(&books, &version).remove(0);
    plans::set_plan_item_referred(&books.db, &request("refer", "refer"), &item, true).unwrap();
    let today = today_text(&books);
    let crown = clinical::complete_procedure(
        &books.db,
        &request("crown", "crown"),
        &completion(&books, CROWN_CODE, tooth("30", None), &today, Some(&item)),
    )
    .unwrap()
    .procedure_id;
    assert_eq!(
        tooth_of(&today_with_plan(&books, &version), "30").layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );
}

#[test]
fn a_plan_item_draws_planned_then_completed_then_planned_again_after_undo() {
    let books = charting();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let item = items_of(&books, &version).remove(0);
    let planned_crown = [planned(LayerKind::Crown, &item, 1)];
    assert_eq!(
        tooth_of(&today_with_plan(&books, &version), "30").layers,
        planned_crown
    );

    let today = today_text(&books);
    let crown = clinical::complete_procedure(
        &books.db,
        &request("crown", "crown"),
        &completion(&books, CROWN_CODE, tooth("30", None), &today, Some(&item)),
    )
    .unwrap()
    .procedure_id;
    assert_eq!(
        tooth_of(&today_with_plan(&books, &version), "30").layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );

    undo(
        &books,
        "undo",
        &creating_command(&books, StreamType::Procedure, &crown),
    );
    assert_eq!(
        tooth_of(&today_with_plan(&books, &version), "30").layers,
        planned_crown
    );
}

#[test]
fn without_a_selected_plan_there_is_no_planned_layer() {
    let books = charting();
    save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let today = state(&books, &today_text(&books));
    assert!(today.teeth.iter().all(is_blank));
}

#[test]
fn an_as_of_view_of_a_past_date_has_no_planned_layer_even_with_a_plan_selected() {
    let books = charting();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let yesterday = building_today(&books.db).pred_opt().unwrap();
    let past = chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        yesterday,
        selected(&version, PlanView::Current),
    )
    .unwrap();
    assert!(past.teeth.iter().all(is_blank));
}

#[test]
fn a_plan_overlay_follows_the_database_clock_so_no_caller_can_overlay_a_past_view() {
    let mut books = charting();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let viewed = building_today(&books.db);
    let on_the_day = chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        viewed,
        selected(&version, PlanView::Current),
    )
    .unwrap();
    assert!(!tooth_of(&on_the_day, "30").layers.is_empty());
    books.db.set_clock(clock_on_day_after(viewed));
    let a_day_later = chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        viewed,
        selected(&version, PlanView::Current),
    )
    .unwrap();
    assert!(a_day_later.teeth.iter().all(is_blank));
}

#[test]
fn default_dentition_shows_primary_t_in_childhood_and_premolar_29_after_t_exfoliates() {
    let books = charting();
    set_birth_date(&books, "2018-05-01");
    let at_eight = state(&books, "2026-11-03");
    assert_eq!(tooth_of(&at_eight, "T").presence, Presence::Erupted);
    assert_eq!(
        tooth_of(&at_eight, "29").presence,
        Presence::Unerupted { impacted: false }
    );
    let at_thirteen = state(&books, "2031-06-01");
    assert_eq!(
        tooth_of(&at_thirteen, "T").presence,
        Presence::Missing {
            reason: Some(MissingReason::Exfoliated)
        }
    );
    assert_eq!(tooth_of(&at_thirteen, "T").presence_set_by, None);
    assert_eq!(tooth_of(&at_thirteen, "29").presence, Presence::Erupted);
}

#[test]
fn without_a_birth_date_the_chart_uses_permanent_dentition() {
    let books = charting();
    let today = state(&books, &today_text(&books));
    assert_eq!(today.teeth.len(), 52);
    for number in 1..=32 {
        assert_eq!(
            tooth_of(&today, &number.to_string()).presence,
            Presence::Erupted,
            "tooth {number}"
        );
    }
    for letter in 'A'..='T' {
        assert_eq!(
            tooth_of(&today, &letter.to_string()).presence,
            Presence::Missing {
                reason: Some(MissingReason::Exfoliated)
            },
            "tooth {letter}"
        );
    }
}

#[test]
fn a_same_day_finding_sorts_before_a_procedure_so_the_restoration_clears_the_caries() {
    let mut books = charting();
    let restoration = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-03-01",
    )
    .procedure_id;
    books.db.set_clock(clock_minutes_later(5));
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-03-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&today, "14").surface(Surface::OcclusalIncisal),
        [layer(
            LayerKind::Restoration,
            Legend::Completed,
            procedure(&restoration)
        )]
    );
}

#[test]
fn same_day_findings_on_a_slot_keep_the_one_recorded_later() {
    let mut books = charting();
    record(
        &books,
        "amalgam",
        &RecordedFinding {
            material: Some(Material::Amalgam),
            ..finding(
                &books,
                "existing_restoration",
                tooth("14", Some("O")),
                "2026-03-01",
            )
        },
    );
    books.db.set_clock(clock_minutes_later(5));
    let composite = record_id(
        &books,
        "composite",
        &RecordedFinding {
            material: Some(Material::Composite),
            ..finding(
                &books,
                "existing_restoration",
                tooth("14", Some("O")),
                "2026-03-01",
            )
        },
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&today, "14").surface(Surface::OcclusalIncisal),
        [Layer {
            material: Some(Material::Composite),
            ..layer(LayerKind::Restoration, Legend::Existing, found(&composite))
        }]
    );
}

const TIE_REPEATS: usize = 50;

fn amalgam_restoration_finding<'a>(books: &'a Books) -> RecordedFinding<'a> {
    RecordedFinding {
        material: Some(Material::Amalgam),
        ..finding(
            books,
            "existing_restoration",
            tooth("14", Some("O")),
            "2026-03-01",
        )
    }
}

#[test]
fn caries_recorded_after_a_restoration_in_the_same_instant_stays_beside_it() {
    for _ in 0..TIE_REPEATS {
        let books = charting();
        let amalgam = record_id(&books, "amalgam", &amalgam_restoration_finding(&books));
        let caries = record_id(
            &books,
            "caries",
            &finding(&books, "caries", tooth("14", Some("O")), "2026-03-01"),
        );
        let today = state(&books, &today_text(&books));
        assert_eq!(
            tooth_of(&today, "14").surface(Surface::OcclusalIncisal),
            [
                Layer {
                    material: Some(Material::Amalgam),
                    ..layer(LayerKind::Restoration, Legend::Existing, found(&amalgam))
                },
                layer(LayerKind::Caries, Legend::Condition, found(&caries))
            ]
        );
    }
}

#[test]
fn a_restoration_recorded_after_caries_in_the_same_instant_clears_the_caries() {
    for _ in 0..TIE_REPEATS {
        let books = charting();
        record(
            &books,
            "caries",
            &finding(&books, "caries", tooth("14", Some("O")), "2026-03-01"),
        );
        let amalgam = record_id(&books, "amalgam", &amalgam_restoration_finding(&books));
        let today = state(&books, &today_text(&books));
        assert_eq!(
            tooth_of(&today, "14").surface(Surface::OcclusalIncisal),
            [Layer {
                material: Some(Material::Amalgam),
                ..layer(LayerKind::Restoration, Legend::Existing, found(&amalgam))
            }]
        );
    }
}

#[test]
fn unparseable_targets_go_to_unplaced_and_paint_no_tooth() {
    let books = charting();
    let unknown_tooth = record_id(
        &books,
        "tooth-99",
        &finding(&books, "caries", tooth("99", Some("O")), "2026-02-02"),
    );
    let fdi = record_id(
        &books,
        "fdi",
        &finding(
            &books,
            "caries",
            AnatomicalTargetInput {
                numbering_system: Some("fdi"),
                ..tooth("36", Some("O"))
            },
            "2026-02-03",
        ),
    );
    let unknown_surface = record_id(
        &books,
        "surface-x",
        &finding(&books, "caries", tooth("14", Some("X")), "2026-02-04"),
    );
    let beyond_supernumeraries = record_id(
        &books,
        "tooth-83",
        &finding(&books, "caries", tooth("83", Some("O")), "2026-02-05"),
    );
    let unknown_primary_supernumerary = record_id(
        &books,
        "tooth-us",
        &finding(&books, "caries", tooth("US", Some("O")), "2026-02-06"),
    );
    let today = state(&books, &today_text(&books));
    let unplaced: Vec<&EntryId> = today.unplaced.iter().map(|entry| &entry.source).collect();
    assert_eq!(
        unplaced,
        [
            &found(&unknown_tooth),
            &found(&fdi),
            &found(&unknown_surface),
            &found(&beyond_supernumeraries),
            &found(&unknown_primary_supernumerary)
        ]
    );
    assert_eq!(today.unplaced[0].target.tooth.as_deref(), Some("99"));
    assert!(today.teeth.iter().all(is_blank));
    assert_eq!(today.teeth.len(), 52);
}

#[test]
fn a_denture_paints_its_arch_layer_and_leaves_tooth_presence_alone() {
    let books = charting();
    let full = record_id(
        &books,
        "full",
        &finding(
            &books,
            "existing_denture_full",
            region("arch", "upper"),
            "2026-02-01",
        ),
    );
    let partial = record_id(
        &books,
        "partial",
        &finding(
            &books,
            "existing_denture_partial",
            region("arch", "lower"),
            "2026-02-01",
        ),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        today.upper_arch,
        [layer(
            LayerKind::DentureFull,
            Legend::Existing,
            found(&full)
        )]
    );
    assert_eq!(
        today.lower_arch,
        [layer(
            LayerKind::DenturePartial,
            Legend::Existing,
            found(&partial)
        )]
    );
    assert!(today.unplaced.is_empty());
    for number in 1..=32 {
        let tooth = tooth_of(&today, &number.to_string());
        assert_eq!(tooth.presence, Presence::Erupted, "tooth {number}");
        assert!(is_blank(tooth), "tooth {number}");
    }
}

#[test]
fn a_present_finding_brings_back_into_view_the_work_recorded_while_the_tooth_showed_missing() {
    let books = charting();
    complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("19", None),
        "2026-01-10",
    );
    let crown = try_complete(
        &books,
        "crown",
        &with_override(
            completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
            OVERRIDE_REASON,
        ),
    )
    .unwrap();
    let caries = try_record(
        &books,
        "caries",
        &finding_with_override(
            finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .finding_id;
    assert!(is_blank(tooth_of(&state(&books, "2026-03-03"), "19")));
    record(
        &books,
        "present",
        &finding(&books, "present", tooth("19", None), "2026-03-05"),
    );
    let shown = state(&books, "2026-03-06");
    let tooth_19 = tooth_of(&shown, "19");
    assert_eq!(tooth_19.presence, Presence::Erupted);
    assert!(
        tooth_19
            .layers
            .iter()
            .any(|layer| layer.source == procedure(&crown.procedure_id))
    );
    assert!(
        tooth_19
            .surface(Surface::OcclusalIncisal)
            .iter()
            .any(|layer| layer.source == found(&caries))
    );
}

#[test]
fn recording_a_tooth_missing_is_never_refused_even_when_the_chart_already_shows_it_missing() {
    let books = charting();
    record(
        &books,
        "missing",
        &missing_finding(&books, "2", "2026-02-01", MissingReason::Congenital),
    );
    record(
        &books,
        "duplicate",
        &missing_finding(&books, "2", "2026-02-02", MissingReason::Congenital),
    );
    assert!(failed_audits(&books, "record_finding").is_empty());
}

const OVERRIDE_REASON: &str = "patient insists on work over the extraction site";
const OVERRIDE_ACTION: &str = "override_missing_tooth";

fn refused_tooth<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> String {
    match outcome {
        Err(CommandError::Clinical(ClinicalError::ToothShownMissing { tooth })) => tooth,
        other => panic!("expected a missing tooth refusal, got {other:?}"),
    }
}

fn reason_required<T: std::fmt::Debug>(outcome: Result<T, CommandError>) {
    assert!(
        matches!(
            outcome,
            Err(CommandError::Clinical(ClinicalError::ReasonRequired))
        ),
        "{outcome:?}"
    );
}

fn try_complete(
    books: &Books,
    key: &str,
    procedure: &CompletedProcedure,
) -> Result<ProcedureCompletion, CommandError> {
    clinical::complete_procedure(&books.db, &request(key, key), procedure)
}

fn try_record(
    books: &Books,
    key: &str,
    finding: &RecordedFinding,
) -> Result<FindingRecording, CommandError> {
    clinical::record_finding(&books.db, &request(key, key), finding)
}

fn with_override<'a>(procedure: CompletedProcedure<'a>, reason: &'a str) -> CompletedProcedure<'a> {
    CompletedProcedure {
        missing_tooth_override: Some(reason),
        ..procedure
    }
}

fn finding_with_override<'a>(finding: RecordedFinding<'a>, reason: &'a str) -> RecordedFinding<'a> {
    RecordedFinding {
        missing_tooth_override: Some(reason),
        ..finding
    }
}

fn override_in_event(
    books: &Books,
    stream_type: StreamType,
    stream_id: &str,
) -> (String, Option<String>) {
    let payload = chart_events::read_stream(&books.db, stream_type, stream_id)
        .unwrap()
        .remove(0)
        .payload;
    books
        .db
        .conn()
        .query_row(
            "SELECT json_type(?1, '$.missing_tooth_override'), \
                    json_extract(?1, '$.missing_tooth_override')",
            [payload],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn written_rows(books: &Books) -> (i64, i64, i64, i64) {
    (
        count(&books.db, "SELECT COUNT(*) FROM procedure"),
        count(&books.db, "SELECT COUNT(*) FROM finding"),
        count(&books.db, "SELECT COUNT(*) FROM chart_event"),
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
    )
}

fn failed_audits(books: &Books, action: &str) -> Vec<ReadAudit> {
    read_audits(books, action)
        .into_iter()
        .filter(|audit| audit.outcome == "failed")
        .collect()
}

#[test]
fn a_procedure_on_a_missing_tooth_is_refused_and_writes_nothing_but_one_failed_audit_row() {
    let books = charting();
    extract(&books, "19");
    let before = written_rows(&books);
    let outcome = try_complete(
        &books,
        "crown",
        &completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
    );
    assert_eq!(refused_tooth(outcome), "19");
    let after = written_rows(&books);
    assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2));
    assert_eq!(after.3, before.3 + 1);
    let failed = failed_audits(&books, "complete_procedure");
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].patient_id.as_deref(),
        Some(books.patient_id.as_str())
    );
    assert!(read_audits(&books, OVERRIDE_ACTION).is_empty());
}

#[test]
fn a_finding_on_a_missing_tooth_is_refused_and_writes_nothing_but_one_failed_audit_row() {
    let books = charting();
    extract(&books, "19");
    let before = written_rows(&books);
    let outcome = try_record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
    );
    assert_eq!(refused_tooth(outcome), "19");
    let after = written_rows(&books);
    assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2));
    assert_eq!(after.3, before.3 + 1);
    let failed = failed_audits(&books, "record_finding");
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].patient_id.as_deref(),
        Some(books.patient_id.as_str())
    );
    assert!(read_audits(&books, OVERRIDE_ACTION).is_empty());
}

#[test]
fn a_procedure_on_a_missing_tooth_with_an_override_is_saved_and_audited_beside_its_own_row() {
    let books = charting();
    extract(&books, "19");
    let completed = try_complete(
        &books,
        "crown",
        &with_override(
            completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
            OVERRIDE_REASON,
        ),
    )
    .unwrap();
    let id = completed.procedure_id;
    assert_eq!(
        override_in_event(&books, StreamType::Procedure, &id),
        ("text".to_string(), Some(OVERRIDE_REASON.to_string()))
    );
    let overrides = read_audits(&books, OVERRIDE_ACTION);
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0].outcome, "success");
    assert_eq!(overrides[0].target_table, "procedure");
    assert_eq!(overrides[0].target_id, id);
    assert_eq!(
        overrides[0].patient_id.as_deref(),
        Some(books.patient_id.as_str())
    );
    let own: Vec<_> = read_audits(&books, "complete_procedure")
        .into_iter()
        .filter(|audit| audit.target_id == id)
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].command_id, overrides[0].command_id);
    assert!(overrides[0].command_id.is_some());
    assert!(failed_audits(&books, "complete_procedure").is_empty());
    let stored = clinical::stored_procedure(&books.db, &READER, &id).unwrap();
    assert!(stored.is_some());
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &id).unwrap(),
        stored
    );
}

#[test]
fn a_finding_on_a_missing_tooth_with_an_override_is_saved_and_audited_beside_its_own_row() {
    let books = charting();
    extract(&books, "19");
    let id = try_record(
        &books,
        "caries",
        &finding_with_override(
            finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .finding_id;
    assert_eq!(
        override_in_event(&books, StreamType::Finding, &id),
        ("text".to_string(), Some(OVERRIDE_REASON.to_string()))
    );
    let overrides = read_audits(&books, OVERRIDE_ACTION);
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0].outcome, "success");
    assert_eq!(overrides[0].target_table, "finding");
    assert_eq!(overrides[0].target_id, id);
    assert_eq!(
        overrides[0].patient_id.as_deref(),
        Some(books.patient_id.as_str())
    );
    let own: Vec<_> = read_audits(&books, "record_finding")
        .into_iter()
        .filter(|audit| audit.target_id == id)
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].command_id, overrides[0].command_id);
    assert!(failed_audits(&books, "record_finding").is_empty());
    let stored = clinical::stored_finding(&books.db, &READER, &id).unwrap();
    assert!(stored.is_some());
    assert_eq!(
        clinical::replay_finding(&books.db, &READER, &id).unwrap(),
        stored
    );
}

#[test]
fn an_entry_saved_with_an_override_leaves_the_tooth_missing_until_an_implant() {
    let books = charting();
    let extraction = complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("19", None),
        "2026-01-10",
    );
    try_complete(
        &books,
        "crown",
        &with_override(
            completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
            OVERRIDE_REASON,
        ),
    )
    .unwrap();
    try_record(
        &books,
        "caries",
        &finding_with_override(
            finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
            OVERRIDE_REASON,
        ),
    )
    .unwrap();
    let today = today_text(&books);
    let still_missing = state(&books, &today);
    assert_eq!(
        tooth_of(&still_missing, "19").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        tooth_of(&still_missing, "19").presence_set_by,
        Some(procedure(&extraction.procedure_id))
    );
    assert!(is_blank(tooth_of(&still_missing, "19")));
    let implant = complete(
        &books,
        "implant",
        IMPLANT_CODE,
        tooth("19", None),
        "2026-04-01",
    )
    .procedure_id;
    let replaced = state(&books, &today);
    assert_eq!(tooth_of(&replaced, "19").presence, Presence::Implant);
    assert_eq!(
        tooth_of(&replaced, "19").presence_set_by,
        Some(procedure(&implant))
    );
}

#[test]
fn an_override_on_a_tooth_not_shown_missing_is_ignored_with_nothing_stored_and_no_audit_row() {
    let books = charting();
    let procedure_id = try_complete(
        &books,
        "crown",
        &with_override(
            completion(&books, CROWN_CODE, tooth("14", None), "2026-03-01", None),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .procedure_id;
    let finding_id = try_record(
        &books,
        "caries",
        &finding_with_override(
            finding(&books, "caries", tooth("14", Some("O")), "2026-03-02"),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .finding_id;
    assert_eq!(
        override_in_event(&books, StreamType::Procedure, &procedure_id),
        ("null".to_string(), None)
    );
    assert_eq!(
        override_in_event(&books, StreamType::Finding, &finding_id),
        ("null".to_string(), None)
    );
    assert!(read_audits(&books, OVERRIDE_ACTION).is_empty());
}

#[test]
fn a_blank_override_on_a_missing_tooth_is_refused_as_a_reason_required() {
    let books = charting();
    extract(&books, "19");
    let before = written_rows(&books);
    for blank in ["", "   "] {
        reason_required(try_complete(
            &books,
            "crown",
            &with_override(
                completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
                blank,
            ),
        ));
        reason_required(try_record(
            &books,
            "caries",
            &finding_with_override(
                finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
                blank,
            ),
        ));
    }
    let after = written_rows(&books);
    assert_eq!((after.0, after.1, after.2), (before.0, before.1, before.2));
    assert!(read_audits(&books, OVERRIDE_ACTION).is_empty());
}

fn extract(books: &Books, tooth_number: &'static str) {
    complete(
        books,
        &format!("extract-{tooth_number}"),
        EXTRACTION_CODE,
        tooth(tooth_number, None),
        "2026-01-10",
    );
}

#[test]
fn a_finding_that_is_itself_a_presence_mark_is_never_refused_on_a_missing_tooth() {
    let books = charting();
    for (number, finding_type) in [
        ("1", "missing"),
        ("2", "present"),
        ("3", "existing_implant"),
        ("4", "existing_pontic"),
        ("5", "unerupted"),
        ("6", "impacted"),
    ] {
        extract(&books, number);
        record(
            &books,
            finding_type,
            &finding(&books, finding_type, tooth(number, None), "2026-03-01"),
        );
    }
    assert!(failed_audits(&books, "record_finding").is_empty());
}

#[test]
fn a_procedure_that_is_itself_a_presence_mark_is_never_refused_on_a_missing_tooth() {
    let books = charting();
    for (number, code) in [
        ("7", IMPLANT_CODE),
        ("8", PONTIC_CODE),
        ("9", EXTRACTION_CODE),
    ] {
        extract(&books, number);
        complete(
            &books,
            &format!("presence-{number}"),
            code,
            tooth(number, None),
            "2026-03-01",
        );
    }
    assert!(failed_audits(&books, "complete_procedure").is_empty());
}

#[test]
fn work_that_paints_on_a_missing_tooth_is_refused_because_it_is_not_a_presence_mark() {
    let books = charting();
    extract(&books, "10");
    let restoration = try_complete(
        &books,
        "restoration",
        &completion(
            &books,
            RESTORATION_CODE,
            tooth("10", Some("O")),
            "2026-03-01",
            None,
        ),
    );
    assert_eq!(refused_tooth(restoration), "10");
    let existing = try_record(
        &books,
        "existing",
        &finding(
            &books,
            "existing_restoration",
            tooth("10", Some("M")),
            "2026-03-02",
        ),
    );
    assert_eq!(refused_tooth(existing), "10");
}

#[test]
fn a_procedure_code_with_no_chart_effect_is_refused_on_a_missing_tooth() {
    let books = charting();
    extract(&books, "10");
    let outcome = try_complete(
        &books,
        "scaling",
        &completion(
            &books,
            NO_EFFECT_CODE,
            tooth("10", None),
            "2026-03-01",
            None,
        ),
    );
    assert_eq!(refused_tooth(outcome), "10");
}

#[test]
fn an_entry_on_a_region_or_arch_is_not_checked_against_missing_teeth() {
    let books = charting();
    extract(&books, "10");
    complete(
        &books,
        "quadrant",
        CROWN_CODE,
        region("quadrant", "upper_left"),
        "2026-03-01",
    );
    complete(
        &books,
        "arch",
        CROWN_CODE,
        region("arch", "upper"),
        "2026-03-02",
    );
    assert!(failed_audits(&books, "complete_procedure").is_empty());
}

#[test]
fn revising_an_overridden_entry_on_a_missing_tooth_is_not_checked_and_writes_no_override_audit() {
    let books = charting();
    extract(&books, "19");
    let crown = try_complete(
        &books,
        "crown",
        &with_override(
            completion(&books, CROWN_CODE, tooth("19", None), "2026-03-01", None),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .procedure_id;
    let caries = try_record(
        &books,
        "caries",
        &finding_with_override(
            finding(&books, "caries", tooth("19", Some("O")), "2026-03-02"),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .finding_id;
    let overrides = read_audits(&books, OVERRIDE_ACTION).len();
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise-crown", "revise-crown"),
        &RevisedProcedure {
            procedure_id: &crown,
            procedure_code_id: CROWN_CODE,
            service_date: date("2026-03-01"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("19", None),
            material: Some(Material::PorcelainCeramic),
            alloy: None,
            reason: "it was a ceramic crown",
        },
    )
    .unwrap();
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise-caries", "revise-caries"),
        &RevisedFinding {
            finding_id: &caries,
            finding_type: "caries",
            observed_on: date("2026-03-02"),
            target: Some(tooth("19", Some("MO"))),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            reason: "it spans two surfaces",
        },
    )
    .unwrap();
    assert_eq!(read_audits(&books, OVERRIDE_ACTION).len(), overrides);
    assert!(failed_audits(&books, "revise_procedure").is_empty());
    assert!(failed_audits(&books, "revise_finding").is_empty());
}

#[test]
fn a_present_finding_on_an_adults_retained_primary_tooth_overrides_the_exfoliated_default() {
    let books = charting();
    set_birth_date(&books, "1990-01-01");
    let before = state(&books, "2026-01-01");
    assert_eq!(
        tooth_of(&before, "T").presence,
        Presence::Missing {
            reason: Some(MissingReason::Exfoliated)
        }
    );
    let present = record_id(
        &books,
        "present",
        &finding(&books, "present", tooth("T", None), "2026-02-01"),
    );
    let after = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&after, "T").presence, Presence::Erupted);
    assert_eq!(tooth_of(&after, "T").presence_set_by, Some(found(&present)));
    let before_observed = state(&books, "2026-01-31");
    assert_eq!(
        tooth_of(&before_observed, "T").presence,
        Presence::Missing {
            reason: Some(MissingReason::Exfoliated)
        }
    );
}

#[test]
fn a_present_finding_on_a_permanent_tooth_that_erupted_early_overrides_the_unerupted_default() {
    let books = charting();
    set_birth_date(&books, "2018-05-01");
    assert_eq!(
        tooth_of(&state(&books, &today_text(&books)), "29").presence,
        Presence::Unerupted { impacted: false }
    );
    record(
        &books,
        "present",
        &finding(&books, "present", tooth("29", None), "2026-06-01"),
    );
    let after = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&after, "29").presence, Presence::Erupted);
}

#[test]
fn a_present_finding_paints_no_layer() {
    let books = charting();
    set_birth_date(&books, "1990-01-01");
    record(
        &books,
        "present",
        &finding(&books, "present", tooth("T", None), "2026-02-01"),
    );
    let today = state(&books, &today_text(&books));
    assert!(today.teeth.iter().all(is_blank));
    assert!(today.upper_arch.is_empty() && today.lower_arch.is_empty());
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_present_finding_keeps_the_work_charted_earlier_because_it_only_corrects_dentition() {
    let books = charting();
    set_birth_date(&books, "1990-01-01");
    let filling = try_record(
        &books,
        "filling",
        &finding_with_override(
            finding(
                &books,
                "existing_restoration",
                tooth("T", Some("O")),
                "2025-01-01",
            ),
            OVERRIDE_REASON,
        ),
    )
    .unwrap()
    .finding_id;
    record(
        &books,
        "present",
        &finding(&books, "present", tooth("T", None), "2026-02-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&today, "T").presence, Presence::Erupted);
    assert_eq!(
        tooth_of(&today, "T").surface(Surface::OcclusalIncisal),
        [layer(
            LayerKind::Restoration,
            Legend::Existing,
            found(&filling)
        )]
    );
}

#[test]
fn a_later_missing_finding_overrides_present_and_a_later_present_overrides_missing() {
    let books = charting();
    let present = record_id(
        &books,
        "present",
        &finding(&books, "present", tooth("5", None), "2026-02-01"),
    );
    assert_eq!(
        tooth_of(&state(&books, "2026-02-15"), "5").presence_set_by,
        Some(found(&present))
    );
    let missing = record_id(
        &books,
        "missing",
        &missing_finding(&books, "5", "2026-03-01", MissingReason::Extracted),
    );
    let after_missing = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&after_missing, "5").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        tooth_of(&after_missing, "5").presence_set_by,
        Some(found(&missing))
    );
    record(
        &books,
        "present-again",
        &finding(&books, "present", tooth("5", None), "2026-04-01"),
    );
    let after_present = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&after_present, "5").presence, Presence::Erupted);
}

#[test]
fn a_crown_clears_the_surface_layers_and_veneer_on_its_tooth() {
    let books = charting();
    record(
        &books,
        "restoration",
        &finding(
            &books,
            "existing_restoration",
            tooth("14", Some("MO")),
            "2025-01-01",
        ),
    );
    record(
        &books,
        "veneer",
        &finding(&books, "existing_veneer", tooth("14", None), "2025-01-02"),
    );
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("B")), "2025-01-03"),
    );
    let crown = complete(&books, "crown", CROWN_CODE, tooth("14", None), "2026-02-01").procedure_id;
    let fourteen = state(&books, &today_text(&books));
    let fourteen = tooth_of(&fourteen, "14");
    assert!(fourteen.surfaces.iter().all(Vec::is_empty));
    assert_eq!(
        fourteen.layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );
}

#[test]
fn a_presence_mark_clears_the_layers_recorded_before_it() {
    let books = charting();
    record(
        &books,
        "crown",
        &finding(&books, "existing_crown", tooth("30", None), "2025-01-01"),
    );
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("30", Some("O")), "2025-01-02"),
    );
    complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("30", None),
        "2026-01-10",
    );
    assert!(is_blank(tooth_of(
        &state(&books, &today_text(&books)),
        "30"
    )));
}

#[test]
fn layers_in_a_slot_paint_existing_then_completed_then_condition_then_planned() {
    let books = charting();
    let fracture = record_id(
        &books,
        "fracture",
        &finding(&books, "fracture", tooth("14", Some("O")), "2026-01-01"),
    );
    let restoration = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-02-01",
    )
    .procedure_id;
    let sealant = record_id(
        &books,
        "sealant",
        &finding(
            &books,
            "existing_sealant",
            tooth("14", Some("O")),
            "2026-03-01",
        ),
    );
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: RESTORATION_CODE,
            phase: 2,
            target: Some(tooth("14", Some("O"))),
            material: None,
            alloy: None,
        }],
    );
    let item = items_of(&books, &version).remove(0);
    assert_eq!(
        tooth_of(&today_with_plan(&books, &version), "14").surface(Surface::OcclusalIncisal),
        [
            layer(LayerKind::Sealant, Legend::Existing, found(&sealant)),
            layer(
                LayerKind::Restoration,
                Legend::Completed,
                procedure(&restoration)
            ),
            layer(LayerKind::Fracture, Legend::Condition, found(&fracture)),
            planned(LayerKind::Restoration, &item, 2),
        ]
    );
}

#[test]
fn a_one_visit_plans_layers_overlay_the_chart_without_clearing_anything() {
    let books = charting();
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-01-01"),
    );
    let filling = record_id(
        &books,
        "filling",
        &finding(
            &books,
            "existing_restoration",
            tooth("3", Some("O")),
            "2026-01-01",
        ),
    );
    let version = save_plan(
        &books,
        "plan",
        &[
            PlannedItem {
                procedure_code_id: RESTORATION_CODE,
                phase: 1,
                target: Some(tooth("14", Some("O"))),
                material: None,
                alloy: None,
            },
            PlannedItem {
                procedure_code_id: CROWN_CODE,
                phase: 1,
                target: Some(tooth("3", None)),
                material: None,
                alloy: None,
            },
        ],
    );
    let restoration_item = item_for_code(&books, &version, RESTORATION_CODE);
    let crown_item = item_for_code(&books, &version, CROWN_CODE);
    let overlay = today_with_plan(&books, &version);
    assert_eq!(
        tooth_of(&overlay, "14").surface(Surface::OcclusalIncisal),
        [
            layer(LayerKind::Caries, Legend::Condition, found(&caries)),
            planned(LayerKind::Restoration, &restoration_item, 1),
        ]
    );
    assert_eq!(
        tooth_of(&overlay, "3").surface(Surface::OcclusalIncisal),
        [layer(
            LayerKind::Restoration,
            Legend::Existing,
            found(&filling)
        )]
    );
    assert_eq!(
        tooth_of(&overlay, "3").layers,
        [planned(LayerKind::Crown, &crown_item, 1)]
    );
}

#[test]
fn impacted_and_unerupted_findings_set_unerupted_presence() {
    let books = charting();
    let impacted = record_id(
        &books,
        "impacted",
        &finding(&books, "impacted", tooth("32", None), "2026-02-01"),
    );
    record(
        &books,
        "unerupted",
        &finding(&books, "unerupted", tooth("1", None), "2026-02-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&today, "32").presence,
        Presence::Unerupted { impacted: true }
    );
    assert_eq!(
        tooth_of(&today, "32").presence_set_by,
        Some(found(&impacted))
    );
    assert_eq!(
        tooth_of(&today, "1").presence,
        Presence::Unerupted { impacted: false }
    );
}

#[test]
fn selecting_a_plan_version_of_another_chart_is_refused() {
    let books = charting();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let version = plans::save_plan_version(
        &books.db,
        &request("other-plan", "other-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &other_chart,
            },
            label: "Option A",
            items: &[],
        },
    )
    .unwrap()
    .version_id;
    let today = building_today(&books.db);
    let outcome = chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        today,
        selected(&version, PlanView::Current),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::ItemOnAnotherChart))
    ));
}

#[test]
fn the_chart_state_of_an_unknown_chart_is_refused() {
    let books = charting();
    let today: NaiveDate = building_today(&books.db);
    let outcome = chart_state::chart_state(
        &books.db,
        &READER,
        "01JA00000000000000000000FE",
        today,
        None,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
}

fn planned_item(
    code: &'static str,
    phase: i64,
    target: AnatomicalTargetInput<'static>,
) -> PlannedItem<'static> {
    PlannedItem {
        procedure_code_id: code,
        phase,
        target: Some(target),
        material: None,
        alloy: None,
    }
}

fn at_visit(books: &Books, version_id: &str, visit: i64) -> ChartState {
    plan_view(books, version_id, PlanView::Visit(visit)).unwrap()
}

fn after_plan(books: &Books, version_id: &str) -> ChartState {
    plan_view(books, version_id, PlanView::After).unwrap()
}

fn complete_plan_item(
    books: &Books,
    key: &str,
    code: &str,
    target: AnatomicalTargetInput,
    item: &str,
) -> String {
    let today = today_text(books);
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &completion(books, code, target, &today, Some(item)),
    )
    .unwrap()
    .procedure_id
}

fn three_visit_plan(books: &Books) -> (String, Vec<String>) {
    let version = save_plan(
        books,
        "three-visit-plan",
        &[
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(CROWN_CODE, 2, tooth("3", None)),
            planned_item(EXTRACTION_CODE, 3, tooth("30", None)),
        ],
    );
    let items = items_of(books, &version);
    (version, items)
}

fn database_snapshot(db: &prakari::db::Db) -> Vec<(String, Vec<Vec<rusqlite::types::Value>>)> {
    let tables: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let mut statement = db
                .conn()
                .prepare(&format!("SELECT * FROM \"{table}\""))
                .unwrap();
            let width = statement.column_count();
            let mut rows: Vec<Vec<rusqlite::types::Value>> = statement
                .query_map([], |row| (0..width).map(|index| row.get(index)).collect())
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            rows.sort_by_key(|row| format!("{row:?}"));
            (table, rows)
        })
        .collect()
}

#[test]
fn a_three_visit_plan_with_the_first_two_visits_completed_still_has_steps() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    complete_plan_item(
        &books,
        "filling",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &items[0],
    );
    complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[1]);
    for visit in [1, 2, 3] {
        assert!(
            plan_view(&books, &version, PlanView::Visit(visit)).is_ok(),
            "visit {visit}"
        );
    }
    assert!(plan_view(&books, &version, PlanView::After).is_ok());
    let current = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&current, "30").layers,
        [planned(LayerKind::Extraction, &items[2], 3)]
    );
}

#[test]
fn the_current_visit_is_the_lowest_visit_with_an_open_item() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let first = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&first, "14").surface(Surface::OcclusalIncisal),
        [planned(LayerKind::Restoration, &items[0], 1)]
    );
    assert!(tooth_of(&first, "3").layers.is_empty());

    complete_plan_item(
        &books,
        "filling",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &items[0],
    );
    let second = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&second, "3").layers,
        [planned(LayerKind::Crown, &items[1], 2)]
    );
    assert_eq!(tooth_of(&second, "30").presence, Presence::Erupted);
    assert!(tooth_of(&second, "30").layers.is_empty());
}

#[test]
fn the_current_visit_is_the_first_open_one_even_when_a_later_visit_is_done() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[1]);
    let current = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&current, "14").surface(Surface::OcclusalIncisal),
        [planned(LayerKind::Restoration, &items[0], 1)]
    );
    assert_eq!(tooth_of(&current, "30").presence, Presence::Erupted);
}

#[test]
fn the_current_visit_is_the_last_visit_when_nothing_is_open() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    complete_plan_item(
        &books,
        "filling",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &items[0],
    );
    complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[1]);
    complete_plan_item(
        &books,
        "extraction",
        EXTRACTION_CODE,
        tooth("30", None),
        &items[2],
    );
    let current = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        current,
        plan_view(&books, &version, PlanView::Visit(3)).unwrap()
    );
    assert!(tooth_of(&current, "30").layers.is_empty());
}

#[test]
fn a_step_draws_its_own_visit_faded_and_applies_earlier_open_visits_as_done() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let second = at_visit(&books, &version, 2);
    let done_first = tooth_of(&second, "14");
    assert_eq!(
        done_first.surface(Surface::OcclusalIncisal),
        [planned(LayerKind::Restoration, &items[0], 1)]
    );
    assert_eq!(
        tooth_of(&second, "3").layers,
        [planned(LayerKind::Crown, &items[1], 2)]
    );
    assert_eq!(tooth_of(&second, "30").presence, Presence::Erupted);
    assert!(tooth_of(&second, "30").layers.is_empty());
}

#[test]
fn a_faded_visit_clears_nothing_while_earlier_visits_applied_as_done_do() {
    let books = charting();
    let caries_on_14 = record_id(
        &books,
        "caries-14",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-01-01"),
    );
    let filling_on_3 = record_id(
        &books,
        "filling-3",
        &finding(
            &books,
            "existing_restoration",
            tooth("3", Some("MO")),
            "2026-01-01",
        ),
    );
    let (version, _) = three_visit_plan(&books);
    let second = at_visit(&books, &version, 2);
    assert!(
        tooth_of(&second, "14")
            .surface(Surface::OcclusalIncisal)
            .iter()
            .all(|layer| layer.source != found(&caries_on_14))
    );
    assert!(
        tooth_of(&second, "3")
            .surface(Surface::Mesial)
            .iter()
            .any(|layer| layer.source == found(&filling_on_3))
    );
}

#[test]
fn a_step_applies_still_open_earlier_items_but_takes_completed_ones_as_recorded() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let filling = complete_plan_item(
        &books,
        "filling",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &items[0],
    );
    let third = at_visit(&books, &version, 3);
    assert_eq!(
        tooth_of(&third, "14").surface(Surface::OcclusalIncisal),
        [layer(
            LayerKind::Restoration,
            Legend::Completed,
            procedure(&filling)
        )]
    );
    assert_eq!(
        tooth_of(&third, "3").layers,
        [planned(LayerKind::Crown, &items[1], 2)]
    );
    assert_eq!(
        tooth_of(&third, "30").layers,
        [planned(LayerKind::Extraction, &items[2], 3)]
    );
}

#[test]
fn the_after_plan_view_equals_the_chart_with_every_open_item_applied() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let after = after_plan(&books, &version);
    assert_eq!(
        tooth_of(&after, "14").surface(Surface::OcclusalIncisal),
        [planned(LayerKind::Restoration, &items[0], 1)]
    );
    assert_eq!(
        tooth_of(&after, "3").layers,
        [planned(LayerKind::Crown, &items[1], 2)]
    );
    assert_eq!(
        tooth_of(&after, "30").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        tooth_of(&after, "30").presence_set_by,
        Some(EntryId::PlanItem(items[2].clone()))
    );
    assert!(tooth_of(&after, "30").layers.is_empty());
    assert_ne!(after, at_visit(&books, &version, 3));
}

#[test]
fn the_after_plan_view_keeps_completed_work_as_recorded() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let crown = complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[1]);
    let after = after_plan(&books, &version);
    assert_eq!(
        tooth_of(&after, "3").layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );
    assert!(matches!(
        tooth_of(&after, "30").presence,
        Presence::Missing { .. }
    ));
}

#[test]
fn a_one_visit_plan_refuses_the_after_plan_view() {
    let books = charting();
    let version = save_plan(
        &books,
        "one-visit-plan",
        &[
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(CROWN_CODE, 1, tooth("3", None)),
        ],
    );
    assert!(matches!(
        plan_view(&books, &version, PlanView::After),
        Err(ClinicalError::AfterPlanViewNeedsSeveralVisits)
    ));
}

#[test]
fn a_one_visit_plan_shows_only_the_faded_overlay_for_current_and_its_one_visit() {
    let books = charting();
    let version = save_plan(
        &books,
        "one-visit-plan",
        &[
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(CROWN_CODE, 1, tooth("3", None)),
        ],
    );
    let crown_item = item_for_code(&books, &version, CROWN_CODE);
    let current = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&current, "3").layers,
        [planned(LayerKind::Crown, &crown_item, 1)]
    );
    assert_eq!(current, at_visit(&books, &version, 1));
    for visit in [0, 2] {
        assert!(
            matches!(
                plan_view(&books, &version, PlanView::Visit(visit)),
                Err(ClinicalError::PlanVisitOutOfRange)
            ),
            "visit {visit}"
        );
    }
}

#[test]
fn a_one_visit_plan_that_is_fully_completed_stays_a_one_visit_plan() {
    let books = charting();
    let version = save_plan(
        &books,
        "one-visit-plan",
        &[planned_item(CROWN_CODE, 1, tooth("3", None))],
    );
    let items = items_of(&books, &version);
    complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[0]);
    assert!(matches!(
        plan_view(&books, &version, PlanView::After),
        Err(ClinicalError::AfterPlanViewNeedsSeveralVisits)
    ));
    assert!(plan_view(&books, &version, PlanView::Current).is_ok());
}

#[test]
fn a_plan_whose_other_visits_are_completed_keeps_its_steps() {
    let books = charting();
    let version = save_plan(
        &books,
        "shrinking-plan",
        &[
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(CROWN_CODE, 2, tooth("3", None)),
        ],
    );
    let items = items_of(&books, &version);
    complete_plan_item(&books, "crown", CROWN_CODE, tooth("3", None), &items[1]);
    assert!(plan_view(&books, &version, PlanView::Visit(1)).is_ok());
    assert!(plan_view(&books, &version, PlanView::Visit(2)).is_ok());
    assert!(plan_view(&books, &version, PlanView::After).is_ok());
}

#[test]
fn a_visit_step_outside_the_plans_visits_is_refused() {
    let books = charting();
    let (version, _) = three_visit_plan(&books);
    for visit in [0, -1, 4] {
        assert!(
            matches!(
                plan_view(&books, &version, PlanView::Visit(visit)),
                Err(ClinicalError::PlanVisitOutOfRange)
            ),
            "visit {visit}"
        );
    }
}

#[test]
fn an_undone_completion_reopens_its_item_for_the_current_visit() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let filling = complete_plan_item(
        &books,
        "filling",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &items[0],
    );
    undo(
        &books,
        "undo",
        &creating_command(&books, StreamType::Procedure, &filling),
    );
    let current = plan_view(&books, &version, PlanView::Current).unwrap();
    assert_eq!(
        tooth_of(&current, "14").surface(Surface::OcclusalIncisal),
        [planned(LayerKind::Restoration, &items[0], 1)]
    );
}

#[test]
fn a_planned_crown_applied_as_done_hides_the_existing_mo_restoration() {
    let books = charting();
    let filling = record_id(
        &books,
        "filling",
        &finding(
            &books,
            "existing_restoration",
            tooth("3", Some("MO")),
            "2026-01-01",
        ),
    );
    let (version, items) = three_visit_plan(&books);
    let faded = at_visit(&books, &version, 2);
    assert_eq!(tooth_of(&faded, "3").surface(Surface::Mesial).len(), 1);
    let applied = at_visit(&books, &version, 3);
    let tooth_3 = tooth_of(&applied, "3");
    assert!(tooth_3.surfaces.iter().all(Vec::is_empty));
    assert_eq!(tooth_3.layers, [planned(LayerKind::Crown, &items[1], 2)]);
    assert!(
        tooth_3
            .layers
            .iter()
            .all(|layer| layer.source != found(&filling))
    );
}

#[test]
fn a_planned_extraction_applied_as_done_makes_the_tooth_missing() {
    let books = charting();
    let (version, items) = three_visit_plan(&books);
    let faded = at_visit(&books, &version, 3);
    assert_eq!(tooth_of(&faded, "30").presence, Presence::Erupted);
    let applied = after_plan(&books, &version);
    let tooth_30 = tooth_of(&applied, "30");
    assert_eq!(
        tooth_30.presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        tooth_30.presence_set_by,
        Some(EntryId::PlanItem(items[2].clone()))
    );
}

#[test]
fn a_plan_layer_paints_phase_then_entry_order_when_item_ids_sort_the_other_way() {
    let books = charting();
    const EARLIER_RESTORATION_CODE: &str = "01JA0000000000000000000309";
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'T3009', 'restoration')",
        params![EARLIER_RESTORATION_CODE, PRAKARI_PRACTICE],
    );
    insert_code_editions(&books.db, EARLIER_RESTORATION_CODE, "T3009");
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'T3008', 'restoration')",
        params![LATER_RESTORATION_CODE, PRAKARI_PRACTICE],
    );
    insert_code_editions(&books.db, LATER_RESTORATION_CODE, "T3008");
    let version = save_plan(
        &books,
        "crossed-phases",
        &[
            planned_item(EARLIER_RESTORATION_CODE, 2, tooth("14", Some("O"))),
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(LATER_RESTORATION_CODE, 2, tooth("14", Some("O"))),
        ],
    );
    let earlier = plan_item_id(&books, &version, EARLIER_RESTORATION_CODE);
    let middle = plan_item_id(&books, &version, RESTORATION_CODE);
    let later = plan_item_id(&books, &version, LATER_RESTORATION_CODE);
    assert!(earlier > later);
    let current = tooth_of(&today_with_plan(&books, &version), "14")
        .surface(Surface::OcclusalIncisal)
        .to_vec();
    assert_eq!(current, [planned(LayerKind::Restoration, &middle, 1)]);
    let visit_two = tooth_of(&at_visit(&books, &version, 2), "14")
        .surface(Surface::OcclusalIncisal)
        .to_vec();
    assert_eq!(
        visit_two,
        [
            planned(LayerKind::Restoration, &middle, 1),
            planned(LayerKind::Restoration, &earlier, 2),
            planned(LayerKind::Restoration, &later, 2),
        ]
    );
}

#[test]
fn planned_items_in_one_visit_paint_in_the_order_they_were_entered() {
    let books = charting();
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'T3008', 'restoration')",
        params![LATER_RESTORATION_CODE, PRAKARI_PRACTICE],
    );
    insert_code_editions(&books.db, LATER_RESTORATION_CODE, "T3008");
    let version = save_plan(
        &books,
        "same-visit",
        &[
            planned_item(RESTORATION_CODE, 1, tooth("14", Some("O"))),
            planned_item(LATER_RESTORATION_CODE, 1, tooth("14", Some("O"))),
        ],
    );
    let first = plan_item_id(&books, &version, RESTORATION_CODE);
    let second = plan_item_id(&books, &version, LATER_RESTORATION_CODE);
    let painted = tooth_of(&today_with_plan(&books, &version), "14")
        .surface(Surface::OcclusalIncisal)
        .to_vec();
    assert_eq!(
        painted,
        [
            planned(LayerKind::Restoration, &first, 1),
            planned(LayerKind::Restoration, &second, 1),
        ]
    );
}

fn plan_item_id(books: &Books, version_id: &str, code_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item \
             WHERE version_id = ?1 AND procedure_code_id = ?2",
            params![version_id, code_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn planned_items_apply_by_visit_number_not_by_the_order_they_were_saved() {
    let books = charting();
    let version = save_plan(
        &books,
        "reversed-plan",
        &[
            planned_item(CROWN_CODE, 2, tooth("3", None)),
            planned_item(RESTORATION_CODE, 1, tooth("3", Some("O"))),
            planned_item(EXTRACTION_CODE, 3, tooth("30", None)),
        ],
    );
    let last = after_plan(&books, &version);
    let tooth_3 = tooth_of(&last, "3");
    assert!(tooth_3.surfaces.iter().all(Vec::is_empty));
    assert_eq!(tooth_3.layers.len(), 1);
    assert_eq!(tooth_3.layers[0].kind, LayerKind::Crown);
}

#[test]
fn a_planned_extraction_after_a_recorded_implant_wins_because_plan_items_follow_every_recorded_entry()
 {
    let books = charting();
    let today = today_text(&books);
    let implant = complete(&books, "implant", IMPLANT_CODE, tooth("30", None), &today).procedure_id;
    let (version, items) = three_visit_plan(&books);
    assert_eq!(
        tooth_of(&at_visit(&books, &version, 3), "30").presence_set_by,
        Some(procedure(&implant))
    );
    let last = after_plan(&books, &version);
    assert_eq!(
        tooth_of(&last, "30").presence_set_by,
        Some(EntryId::PlanItem(items[2].clone()))
    );
}

#[test]
fn a_planned_restoration_applied_as_done_clears_caries_on_its_surface() {
    let books = charting();
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-01-01"),
    );
    let (version, _) = three_visit_plan(&books);
    let faded = at_visit(&books, &version, 1);
    assert!(
        tooth_of(&faded, "14")
            .surface(Surface::OcclusalIncisal)
            .iter()
            .any(|layer| layer.source == found(&caries))
    );
    let applied = at_visit(&books, &version, 2);
    assert!(
        tooth_of(&applied, "14")
            .surface(Surface::OcclusalIncisal)
            .iter()
            .all(|layer| layer.source != found(&caries))
    );
}

#[test]
fn a_planned_implant_then_crown_stack_on_a_recorded_missing_tooth() {
    let books = charting();
    record(
        &books,
        "missing",
        &missing_finding(&books, "30", "2026-01-01", MissingReason::Extracted),
    );
    let version = save_plan(
        &books,
        "implant-plan",
        &[
            planned_item(IMPLANT_CODE, 1, tooth("30", None)),
            planned_item(CROWN_CODE, 2, tooth("30", None)),
        ],
    );
    let items = items_of(&books, &version);
    let second = at_visit(&books, &version, 2);
    assert_eq!(tooth_of(&second, "30").presence, Presence::Implant);
    assert_eq!(
        tooth_of(&second, "30").layers,
        [planned(LayerKind::Crown, &items[1], 2)]
    );
    let first = at_visit(&books, &version, 1);
    assert_eq!(
        tooth_of(&first, "30").presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
}

#[test]
fn a_plan_view_of_a_past_date_has_no_planned_layer() {
    let books = charting();
    let (version, _) = three_visit_plan(&books);
    let yesterday = building_today(&books.db).pred_opt().unwrap();
    for view in [PlanView::Current, PlanView::Visit(2), PlanView::After] {
        let past = chart_state::chart_state(
            &books.db,
            &READER,
            &books.chart_id,
            yesterday,
            selected(&version, view),
        )
        .unwrap();
        assert!(past.teeth.iter().all(is_blank), "{view:?}");
        assert_eq!(tooth_of(&past, "30").presence, Presence::Erupted);
    }
}

fn snapshot_without_audit(db: &prakari::db::Db) -> Vec<(String, Vec<Vec<rusqlite::types::Value>>)> {
    database_snapshot(db)
        .into_iter()
        .filter(|(table, _)| table != AUDIT_TABLE)
        .collect()
}

fn chart_read_audits(db: &prakari::db::Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM audit_event \
         WHERE action = 'chart_state' AND outcome = 'success' AND command_id IS NULL",
    )
}

#[test]
fn a_plan_view_writes_nothing_but_its_one_read_audit() {
    let books = charting();
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-01-01"),
    );
    let (version, _) = three_visit_plan(&books);
    let events = count(&books.db, "SELECT COUNT(*) FROM chart_event");
    let audits = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let before = snapshot_without_audit(&books.db);
    let views = [
        PlanView::Current,
        PlanView::Visit(1),
        PlanView::Visit(2),
        PlanView::Visit(3),
        PlanView::After,
    ];
    for view in views {
        plan_view(&books, &version, view).unwrap();
    }
    let refused = plan_view(&books, &version, PlanView::Visit(9));
    assert!(refused.is_err());
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM chart_event"), events);
    assert_eq!(snapshot_without_audit(&books.db), before);
    let views_read = views.len() as i64;
    assert_eq!(chart_read_audits(&books.db), views_read);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        audits + views_read
    );
}

const SCALING: &str = "T3006";

fn code(text: &str) -> LayerSubject {
    LayerSubject::ProcedureCode {
        code: text.to_string(),
        description: text.to_string(),
    }
}

fn described(text: &str, description: &str) -> LayerSubject {
    LayerSubject::ProcedureCode {
        code: text.to_string(),
        description: description.to_string(),
    }
}

fn region_layer(subject: LayerSubject, legend: Legend, source: EntryId) -> Layer {
    Layer {
        subject: Some(subject),
        referred: false,
        ..layer(LayerKind::RegionWork, legend, source)
    }
}

fn region_layers<'a>(state: &'a ChartState, kind: &str, name: Option<&str>) -> &'a [Layer] {
    state
        .region(kind, name)
        .map_or(&[], |region| region.layers.as_slice())
}

#[test]
fn a_planned_quadrant_scaling_is_a_planned_region_layer_and_paints_no_tooth_in_the_quadrant() {
    let books = charting();
    let version = save_plan(
        &books,
        "scaling-plan",
        &[planned_item(
            NO_EFFECT_CODE,
            1,
            region("quadrant", "upper_right"),
        )],
    );
    let item = items_of(&books, &version).remove(0);
    let today = today_with_plan(&books, &version);
    assert_eq!(
        region_layers(&today, "quadrant", Some("upper_right")),
        [Layer {
            visit: Some(1),
            ..region_layer(code(SCALING), Legend::Planned, EntryId::PlanItem(item))
        }]
    );
    assert!(today.teeth.iter().all(is_blank));
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_completed_whole_mouth_procedure_is_a_whole_mouth_region_layer() {
    let books = charting();
    let exam = complete(&books, "exam", NO_EFFECT_CODE, whole_mouth(), "2026-02-01");
    let today = state(&books, &today_text(&books));
    assert_eq!(
        region_layers(&today, "whole_mouth", None),
        [region_layer(
            code(SCALING),
            Legend::Completed,
            procedure(&exam.procedure_id)
        )]
    );
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_completed_arch_procedure_paints_the_arch_layer_beside_the_denture() {
    let books = charting();
    let denture = record_id(
        &books,
        "denture",
        &finding(
            &books,
            "existing_denture_full",
            region("arch", "upper"),
            "2026-01-01",
        ),
    );
    let scaling = complete(
        &books,
        "arch-scaling",
        NO_EFFECT_CODE,
        region("arch", "upper"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        today.upper_arch,
        [
            layer(LayerKind::DentureFull, Legend::Existing, found(&denture)),
            region_layer(
                code(SCALING),
                Legend::Completed,
                procedure(&scaling.procedure_id)
            ),
        ]
    );
    assert!(today.lower_arch.is_empty());
    assert!(today.unplaced.is_empty());
}

#[test]
fn the_latest_mark_wins_within_a_region_so_a_completed_item_replaces_its_plan() {
    let books = charting();
    let version = save_plan(
        &books,
        "scaling-plan",
        &[planned_item(
            NO_EFFECT_CODE,
            1,
            region("quadrant", "lower_left"),
        )],
    );
    let item = items_of(&books, &version).remove(0);
    let done = complete_plan_item(
        &books,
        "scaling-done",
        NO_EFFECT_CODE,
        region("quadrant", "lower_left"),
        &item,
    );
    let today = today_with_plan(&books, &version);
    assert_eq!(
        region_layers(&today, "quadrant", Some("lower_left")),
        [region_layer(
            code(SCALING),
            Legend::Completed,
            procedure(&done)
        )]
    );
}

#[test]
fn a_later_procedure_with_the_same_code_replaces_the_earlier_one_in_its_region() {
    let books = charting();
    complete(
        &books,
        "first",
        NO_EFFECT_CODE,
        region("sextant", "upper_anterior"),
        "2026-01-01",
    );
    let second = complete(
        &books,
        "second",
        NO_EFFECT_CODE,
        region("sextant", "upper_anterior"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        region_layers(&today, "sextant", Some("upper_anterior")),
        [region_layer(
            code(SCALING),
            Legend::Completed,
            procedure(&second.procedure_id)
        )]
    );
}

#[test]
fn region_layers_of_different_codes_stack_in_a_region_and_each_names_its_code() {
    let books = charting();
    let scaling = complete(
        &books,
        "scaling",
        NO_EFFECT_CODE,
        region("quadrant", "upper_left"),
        "2026-01-01",
    );
    let restoration = complete(
        &books,
        "restoration",
        RESTORATION_CODE,
        region("quadrant", "upper_left"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        region_layers(&today, "quadrant", Some("upper_left")),
        [
            region_layer(
                code(SCALING),
                Legend::Completed,
                procedure(&scaling.procedure_id)
            ),
            region_layer(
                code("T3001"),
                Legend::Completed,
                procedure(&restoration.procedure_id)
            ),
        ]
    );
}

#[test]
fn a_region_procedure_paints_whatever_its_chart_effect_and_leaves_the_teeth_alone() {
    let books = charting();
    let restoration = complete(
        &books,
        "quadrant-restoration",
        RESTORATION_CODE,
        region("quadrant", "upper_right"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        region_layers(&today, "quadrant", Some("upper_right")),
        [region_layer(
            code("T3001"),
            Legend::Completed,
            procedure(&restoration.procedure_id)
        )]
    );
    assert!(today.teeth.iter().all(is_blank));
    assert!(today.unplaced.is_empty());
}

#[test]
fn the_same_region_name_under_another_region_kind_is_a_separate_region() {
    let books = charting();
    complete(
        &books,
        "quadrant",
        NO_EFFECT_CODE,
        region("quadrant", "upper_right"),
        "2026-02-01",
    );
    let sextant = complete(
        &books,
        "sextant",
        NO_EFFECT_CODE,
        region("sextant", "upper_right"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(today.regions.len(), 2);
    assert_eq!(
        region_layers(&today, "sextant", Some("upper_right"))[0].source,
        procedure(&sextant.procedure_id)
    );
}

#[test]
fn a_faded_planned_region_layer_paints_after_the_completed_one_and_clears_nothing() {
    let books = charting();
    let done = complete(
        &books,
        "scaling-done",
        NO_EFFECT_CODE,
        region("quadrant", "lower_right"),
        "2026-02-01",
    );
    let version = save_plan(
        &books,
        "scaling-again",
        &[planned_item(
            NO_EFFECT_CODE,
            1,
            region("quadrant", "lower_right"),
        )],
    );
    let item = items_of(&books, &version).remove(0);
    let today = today_with_plan(&books, &version);
    assert_eq!(
        region_layers(&today, "quadrant", Some("lower_right")),
        [
            region_layer(
                code(SCALING),
                Legend::Completed,
                procedure(&done.procedure_id)
            ),
            Layer {
                visit: Some(1),
                ..region_layer(code(SCALING), Legend::Planned, EntryId::PlanItem(item))
            },
        ]
    );
}

#[test]
fn a_supernumerary_tooth_appears_only_once_an_entry_targets_it_and_names_its_parent() {
    let books = charting();
    assert!(state(&books, &today_text(&books)).tooth("51").is_none());

    let restoration = record_id(
        &books,
        "supernumerary-restoration",
        &finding(
            &books,
            "existing_restoration",
            tooth("51", Some("O")),
            "2026-01-01",
        ),
    );
    let today = state(&books, &today_text(&books));
    let supernumerary = tooth_of(&today, "51");
    assert_eq!(supernumerary.parent.as_deref(), Some("1"));
    assert_eq!(supernumerary.presence, Presence::Erupted);
    assert_eq!(
        supernumerary.surface(Surface::OcclusalIncisal),
        [layer(
            LayerKind::Restoration,
            Legend::Existing,
            found(&restoration)
        )]
    );
    assert!(today.tooth("52").is_none());
    assert_eq!(tooth_of(&today, "1").parent, None);
    assert!(is_blank(tooth_of(&today, "1")));
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_primary_supernumerary_sits_beside_its_primary_tooth() {
    let books = charting();
    let caries = record_id(
        &books,
        "as-caries",
        &finding(&books, "caries", tooth("AS", Some("O")), "2026-01-01"),
    );
    let today = state(&books, &today_text(&books));
    let supernumerary = tooth_of(&today, "AS");
    assert_eq!(supernumerary.parent.as_deref(), Some("A"));
    assert_eq!(
        supernumerary.surface(Surface::OcclusalIncisal),
        [layer(LayerKind::Caries, Legend::Condition, found(&caries))]
    );
    assert!(is_blank(tooth_of(&today, "A")));
    assert!(today.unplaced.is_empty());
}

#[test]
fn a_supernumerary_has_no_default_dentition_so_an_adults_primary_supernumerary_is_erupted() {
    let books = charting();
    set_birth_date(&books, "1980-01-01");
    record(
        &books,
        "ts-caries",
        &finding(&books, "caries", tooth("TS", Some("O")), "2026-01-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&today, "TS").presence, Presence::Erupted);
    assert_eq!(
        tooth_of(&today, "T").presence,
        Presence::Missing {
            reason: Some(MissingReason::Exfoliated)
        }
    );
}

#[test]
fn an_extraction_makes_a_supernumerary_missing_and_clears_its_earlier_layers() {
    let books = charting();
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("51", Some("O")), "2026-01-01"),
    );
    let extraction = complete(
        &books,
        "extract-51",
        EXTRACTION_CODE,
        tooth("51", None),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    let supernumerary = tooth_of(&today, "51");
    assert_eq!(
        supernumerary.presence,
        Presence::Missing {
            reason: Some(MissingReason::Extracted)
        }
    );
    assert_eq!(
        supernumerary.presence_set_by,
        Some(procedure(&extraction.procedure_id))
    );
    assert!(is_blank(supernumerary));
    assert_eq!(tooth_of(&today, "1").presence, Presence::Erupted);
}

#[test]
fn a_crown_on_a_supernumerary_clears_its_surface_layers() {
    let books = charting();
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("82", Some("O")), "2026-01-01"),
    );
    let crown = complete(&books, "crown", CROWN_CODE, tooth("82", None), "2026-02-01");
    let today = state(&books, &today_text(&books));
    let supernumerary = tooth_of(&today, "82");
    assert_eq!(supernumerary.parent.as_deref(), Some("32"));
    assert_eq!(
        supernumerary.layers,
        [layer(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown.procedure_id)
        )]
    );
    assert!(supernumerary.surface(Surface::OcclusalIncisal).is_empty());
}

#[test]
fn an_entry_on_a_missing_supernumerary_is_refused_like_any_missing_tooth() {
    let books = charting();
    complete(
        &books,
        "extract-51",
        EXTRACTION_CODE,
        tooth("51", None),
        "2026-01-01",
    );
    let today = today_text(&books);
    let restoration = clinical::complete_procedure(
        &books.db,
        &request("restore-51", "restore-51"),
        &completion(
            &books,
            RESTORATION_CODE,
            tooth("51", Some("O")),
            &today,
            None,
        ),
    );
    assert_eq!(refused_tooth(restoration), "51");
}

#[test]
fn a_planned_supernumerary_crown_draws_on_the_supernumerary_only_when_it_is_planned() {
    let books = charting();
    let version = save_plan(
        &books,
        "supernumerary-plan",
        &[planned_item(CROWN_CODE, 1, tooth("51", None))],
    );
    let item = items_of(&books, &version).remove(0);
    assert!(state(&books, &today_text(&books)).tooth("51").is_none());
    let today = today_with_plan(&books, &version);
    assert_eq!(
        tooth_of(&today, "51").layers,
        [planned(LayerKind::Crown, &item, 1)]
    );
}

#[test]
fn an_implant_on_a_supernumerary_clears_the_layers_recorded_before_it() {
    let books = charting();
    record(
        &books,
        "caries",
        &finding(&books, "caries", tooth("51", Some("O")), "2026-01-01"),
    );
    complete(
        &books,
        "implant",
        IMPLANT_CODE,
        tooth("51", None),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&today, "51").presence, Presence::Implant);
    assert!(is_blank(tooth_of(&today, "51")));
}

fn bridge_item<'a>(
    code: &'a str,
    number: &'static str,
    material: Material,
    alloy: Option<AlloyGrade>,
) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase: 1,
        target: Some(tooth(number, None)),
        material: Some(material),
        alloy,
    }
}

#[test]
fn an_existing_pfm_crown_projects_with_its_material() {
    let books = charting();
    let crown = record_id(
        &books,
        "pfm-crown",
        &RecordedFinding {
            material: Some(Material::PorcelainFusedToMetal),
            ..finding(&books, "existing_crown", tooth("19", None), "2026-02-01")
        },
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        tooth_of(&today, "19").layers,
        [Layer {
            material: Some(Material::PorcelainFusedToMetal),
            ..layer(LayerKind::Crown, Legend::Existing, found(&crown))
        }]
    );
}

#[test]
fn a_planned_pfm_high_noble_bridge_projects_material_and_alloy_on_its_retainers_and_pontic() {
    let books = charting();
    let version = save_plan(
        &books,
        "bridge",
        &[
            bridge_item(
                BRIDGE_RETAINER_CODE,
                "20",
                Material::PorcelainFusedToMetal,
                Some(AlloyGrade::HighNoble),
            ),
            bridge_item(
                PONTIC_CODE,
                "21",
                Material::PorcelainFusedToMetal,
                Some(AlloyGrade::HighNoble),
            ),
            bridge_item(
                BRIDGE_RETAINER_CODE,
                "22",
                Material::PorcelainFusedToMetal,
                Some(AlloyGrade::HighNoble),
            ),
        ],
    );
    let retainers: Vec<String> = ["20", "22"]
        .iter()
        .map(|number| {
            books
                .db
                .conn()
                .query_row(
                    "SELECT item.id FROM treatment_plan_item item \
                     JOIN anatomical_target target ON target.plan_item_id = item.id \
                     WHERE item.version_id = ?1 AND target.tooth = ?2",
                    [version.as_str(), number],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .collect();
    let pontic = item_for_code(&books, &version, PONTIC_CODE);
    let chart = today_with_plan(&books, &version);
    for (number, item) in ["20", "22"].iter().zip(&retainers) {
        assert_eq!(
            tooth_of(&chart, number).layers,
            [Layer {
                material: Some(Material::PorcelainFusedToMetal),
                alloy: Some(AlloyGrade::HighNoble),
                ..planned(LayerKind::BridgeRetainer, item, 1)
            }]
        );
    }
    assert_eq!(
        tooth_of(&chart, "21").layers,
        [Layer {
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
            ..planned(LayerKind::Pontic, &pontic, 1)
        }]
    );
}

#[test]
fn each_alloy_grade_projects_as_recorded_on_a_planned_gold_crown() {
    let books = charting();
    let teeth = ["8", "9", "10"];
    let items: Vec<PlannedItem> = teeth
        .iter()
        .zip(AlloyGrade::ALL)
        .map(|(number, grade)| bridge_item(CROWN_CODE, number, Material::Gold, Some(grade)))
        .collect();
    let version = save_plan(&books, "grades", &items);
    let chart = today_with_plan(&books, &version);
    for (number, grade) in teeth.iter().zip(AlloyGrade::ALL) {
        let layers = &tooth_of(&chart, number).layers;
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].material, Some(Material::Gold));
        assert_eq!(layers[0].alloy, Some(grade));
    }
}

#[test]
fn a_planned_item_without_alloy_projects_none_so_the_grade_is_never_invented() {
    let books = charting();
    let version = save_plan(
        &books,
        "no-alloy",
        &[bridge_item(CROWN_CODE, "30", Material::Gold, None)],
    );
    let chart = today_with_plan(&books, &version);
    assert_eq!(tooth_of(&chart, "30").layers[0].alloy, None);
}

fn pfm_high_noble(kind: LayerKind, legend: Legend, source: EntryId) -> Layer {
    Layer {
        material: Some(Material::PorcelainFusedToMetal),
        alloy: Some(AlloyGrade::HighNoble),
        ..layer(kind, legend, source)
    }
}

#[test]
fn completing_a_planned_pfm_high_noble_bridge_projects_completed_layers_with_material_and_alloy_pontic_included()
 {
    let books = charting();
    let units = [
        ("20", BRIDGE_RETAINER_CODE, LayerKind::BridgeRetainer),
        ("21", PONTIC_CODE, LayerKind::Pontic),
        ("22", BRIDGE_RETAINER_CODE, LayerKind::BridgeRetainer),
    ];
    let items: Vec<PlannedItem> = units
        .iter()
        .map(|(number, code, _)| {
            bridge_item(
                code,
                number,
                Material::PorcelainFusedToMetal,
                Some(AlloyGrade::HighNoble),
            )
        })
        .collect();
    let version = save_plan(&books, "bridge", &items);
    let today = today_text(&books);
    let mut completed = Vec::new();
    for (number, code, kind) in units {
        let item: String = books
            .db
            .conn()
            .query_row(
                "SELECT item.id FROM treatment_plan_item item \
                 JOIN anatomical_target target ON target.plan_item_id = item.id \
                 WHERE item.version_id = ?1 AND target.tooth = ?2",
                [version.as_str(), number],
                |row| row.get(0),
            )
            .unwrap();
        let procedure_id = clinical::complete_procedure(
            &books.db,
            &request(number, number),
            &completion(&books, code, tooth(number, None), &today, Some(&item)),
        )
        .unwrap()
        .procedure_id;
        completed.push((number, kind, procedure_id));
    }
    let chart = state(&books, &today);
    for (number, kind, procedure_id) in &completed {
        assert_eq!(
            tooth_of(&chart, number).layers,
            [pfm_high_noble(
                *kind,
                Legend::Completed,
                procedure(procedure_id)
            )],
            "{number}"
        );
    }
    assert_eq!(tooth_of(&chart, "21").presence, Presence::Pontic);
}

#[test]
fn a_done_line_without_a_plan_projects_the_material_and_alloy_it_was_given() {
    let books = charting();
    let today = today_text(&books);
    let crown = clinical::complete_procedure(
        &books.db,
        &request("crown", "crown"),
        &CompletedProcedure {
            material: Some(Material::Gold),
            alloy: Some(AlloyGrade::Noble),
            ..completion(&books, CROWN_CODE, tooth("30", None), &today, None)
        },
    )
    .unwrap()
    .procedure_id;
    assert_eq!(
        tooth_of(&state(&books, &today), "30").layers,
        [Layer {
            material: Some(Material::Gold),
            alloy: Some(AlloyGrade::Noble),
            ..layer(LayerKind::Crown, Legend::Completed, procedure(&crown))
        }]
    );
}

#[test]
fn a_revised_procedure_projects_its_revised_material_and_alloy() {
    let books = charting();
    let today = today_text(&books);
    let crown = complete(&books, "crown", CROWN_CODE, tooth("30", None), &today).procedure_id;
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "revise"),
        &RevisedProcedure {
            procedure_id: &crown,
            procedure_code_id: CROWN_CODE,
            service_date: date(&today),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("30", None),
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
            reason: "it was a PFM high noble crown",
        },
    )
    .unwrap();
    assert_eq!(
        tooth_of(&state(&books, &today), "30").layers,
        [pfm_high_noble(
            LayerKind::Crown,
            Legend::Completed,
            procedure(&crown)
        )]
    );
}

#[test]
fn an_existing_pfm_crown_finding_projects_its_alloy() {
    let books = charting();
    let crown = record_id(
        &books,
        "pfm-crown",
        &RecordedFinding {
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
            ..finding(&books, "existing_crown", tooth("19", None), "2026-02-01")
        },
    );
    assert_eq!(
        tooth_of(&state(&books, &today_text(&books)), "19").layers,
        [pfm_high_noble(
            LayerKind::Crown,
            Legend::Existing,
            found(&crown)
        )]
    );
}

#[test]
fn an_existing_pontic_sets_the_pontic_presence_and_paints_an_existing_pontic_layer() {
    let books = charting();
    let pontic = record_id(
        &books,
        "existing-pontic",
        &finding(&books, "existing_pontic", tooth("5", None), "2026-02-01"),
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(tooth_of(&today, "5").presence, Presence::Pontic);
    assert_eq!(
        tooth_of(&today, "5").layers,
        [layer(LayerKind::Pontic, Legend::Existing, found(&pontic))]
    );
}

const SERVER_BEHIND_CHICAGO_AND_DENVER: &str = "2026-11-04T18:30:00-12:00";
const DENVER_DAY: &str = "2026-11-04";
const CHICAGO_DAY: &str = "2026-11-05";

fn charting_at_a_chicago_office_while_denver_is_a_day_behind() -> Books {
    let mut books = charting();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "UPDATE patient SET home_office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &books.patient_id],
    );
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339(SERVER_BEHIND_CHICAGO_AND_DENVER).unwrap(),
    ));
    books
}

#[test]
fn the_planned_layer_shows_for_the_building_day_of_the_charts_office() {
    let books = charting_at_a_chicago_office_while_denver_is_a_day_behind();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let view = |day: &str| {
        chart_state::chart_state(
            &books.db,
            &READER,
            &books.chart_id,
            date(day),
            selected(&version, PlanView::Current),
        )
        .unwrap()
    };
    assert!(!tooth_of(&view(CHICAGO_DAY), "30").layers.is_empty());
    assert!(view(DENVER_DAY).teeth.iter().all(is_blank));
}

#[test]
fn the_missing_tooth_refusal_sees_entries_dated_the_building_day_of_the_charts_office() {
    let books = charting_at_a_chicago_office_while_denver_is_a_day_behind();
    complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("19", None),
        CHICAGO_DAY,
    );
    let crown = try_complete(
        &books,
        "crown",
        &completion(&books, CROWN_CODE, tooth("19", None), CHICAGO_DAY, None),
    );
    assert_eq!(refused_tooth(crown), "19");
}

const HONOLULU_BUILDING: &str = "01JA0000000000000000000022";
const HONOLULU_OFFICE: &str = "01JA0000000000000000000023";
const SERVER_AHEAD_OF_HONOLULU_AND_DENVER: &str = "2026-11-05T17:00:00+09:00";
const HONOLULU_DAY: &str = "2026-11-04";
const UTC_AND_PRACTICE_DAY: &str = "2026-11-05";

fn charting_at_a_honolulu_office_while_utc_and_denver_are_a_day_ahead() -> Books {
    let mut books = charting();
    execute(
        &books.db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '1 Ala Moana', 'Honolulu', 'HI', '96814', 'Pacific/Honolulu')",
        [HONOLULU_BUILDING],
    );
    insert_prakari_office(
        &books.db,
        HONOLULU_OFFICE,
        PRAKARI_PRACTICE,
        HONOLULU_BUILDING,
    );
    execute(
        &books.db,
        "UPDATE patient SET home_office_id = ?1 WHERE id = ?2",
        [HONOLULU_OFFICE, &books.patient_id],
    );
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339(SERVER_AHEAD_OF_HONOLULU_AND_DENVER).unwrap(),
    ));
    books
}

#[test]
fn the_planned_layer_shows_for_the_building_day_of_an_office_behind_utc_and_the_practice_day() {
    let books = charting_at_a_honolulu_office_while_utc_and_denver_are_a_day_ahead();
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let view = |day: &str| {
        chart_state::chart_state(
            &books.db,
            &READER,
            &books.chart_id,
            date(day),
            selected(&version, PlanView::Current),
        )
        .unwrap()
    };
    assert!(!tooth_of(&view(HONOLULU_DAY), "30").layers.is_empty());
    assert!(view(UTC_AND_PRACTICE_DAY).teeth.iter().all(is_blank));
}

#[test]
fn the_missing_tooth_refusal_ignores_entries_dated_after_the_building_day_of_an_office_behind_utc()
{
    let books = charting_at_a_honolulu_office_while_utc_and_denver_are_a_day_ahead();
    complete(
        &books,
        "extract",
        EXTRACTION_CODE,
        tooth("19", None),
        UTC_AND_PRACTICE_DAY,
    );
    complete(&books, "crown", CROWN_CODE, tooth("19", None), HONOLULU_DAY);
}

fn seat_colleague(books: &Books) {
    insert_user_with_template(&books.db, COLLEAGUE, "Dr. Cole", "dds");
}

fn listed(books: &Books, user_id: &str) -> Vec<ChartEntryRef> {
    chart_state::chart_entries(&books.db, &Reader { user_id }, &books.chart_id).unwrap()
}

fn one<'a>(entries: &'a [ChartEntryRef], id: &str) -> &'a ChartEntryRef {
    entries.iter().find(|entry| entry.id == id).unwrap()
}

fn stops_of(books: &Books) -> Vec<ChartStop> {
    chart_state::chart_stops(&books.db, &READER, &books.chart_id).unwrap()
}

fn creating_position(books: &Books, stream: &str, id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT position FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND stream_seq = 1",
            params![stream, id],
            |row| row.get(0),
        )
        .unwrap()
}

fn named_provider(books: &Books, provider_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn command_at(books: &Books, stream: &str, id: &str, seq: i64) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event \
             WHERE stream_type = ?1 AND stream_id = ?2 AND stream_seq = ?3",
            params![stream, id, seq],
            |row| row.get(0),
        )
        .unwrap()
}

struct Shape<'a> {
    id: &'a str,
    stream: ChartEntryStream,
    tooth: Option<&'a str>,
    surfaces: Option<&'a str>,
    region_kind: Option<&'a str>,
    region: Option<&'a str>,
    kind: &'a str,
    material: Option<Material>,
    label: &'a str,
    on: &'a str,
}

fn shown(books: &Books, shape: Shape) -> ChartEntryRef {
    let (stream_name, status) = match shape.stream {
        ChartEntryStream::Finding => ("finding", "recorded"),
        ChartEntryStream::Procedure => ("procedure", "completed"),
    };
    let command_id = command_at(books, stream_name, shape.id, 1);
    let provider = match shape.stream {
        ChartEntryStream::Finding => None,
        ChartEntryStream::Procedure => Some(named_provider(books, PRAKARI_PROVIDER)),
    };
    ChartEntryRef {
        id: shape.id.to_string(),
        stream: shape.stream,
        command_id: command_id.clone(),
        tooth: shape.tooth.map(str::to_string),
        surfaces: shape.surfaces.map(str::to_string),
        region_kind: shape.region_kind.map(str::to_string),
        region: shape.region.map(str::to_string),
        kind: shape.kind.to_string(),
        material: shape.material,
        label: shape.label.to_string(),
        status: status.to_string(),
        date: date(shape.on),
        provider,
        position: creating_position(books, stream_name, shape.id),
        undoable_by_reader: true,
        undo_command_id: Some(command_id),
        is_extraction: shape.stream == ChartEntryStream::Procedure && shape.kind == "extraction",
    }
}

fn finding_status(books: &Books, id: &str) -> String {
    books
        .db
        .conn()
        .query_row("SELECT status FROM finding WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadAudit {
    outcome: String,
    target_table: String,
    target_id: String,
    patient_id: Option<String>,
    command_id: Option<String>,
}

fn read_audits(books: &Books, action: &str) -> Vec<ReadAudit> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT outcome, target_table, target_id, patient_id, command_id \
             FROM audit_event WHERE action = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([action], |row| {
            Ok(ReadAudit {
                outcome: row.get(0)?,
                target_table: row.get(1)?,
                target_id: row.get(2)?,
                patient_id: row.get(3)?,
                command_id: row.get(4)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn undoable_by_reader_is_true_for_the_creator_on_the_same_day_with_no_later_event() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    let created = command_at(&books, "finding", &finding_id, 1);
    let authored = listed(&books, PRAKARI_ACTOR);
    let entry = one(&authored, &finding_id);
    assert!(entry.undoable_by_reader);
    assert_eq!(entry.undo_command_id.as_deref(), Some(created.as_str()));
    let undo_command_id = entry.undo_command_id.clone().unwrap();
    clinical_corrections::undo(
        &books.db,
        &request("undo", "undo"),
        &undo_command_id,
        "charted by mistake",
    )
    .unwrap();
    assert!(
        listed(&books, PRAKARI_ACTOR)
            .iter()
            .all(|entry| entry.id != finding_id)
    );
    assert_eq!(finding_status(&books, &finding_id), "entered_in_error");
}

#[test]
fn undoable_by_reader_is_false_for_another_user() {
    let books = charting();
    seat_colleague(&books);
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    insert_user_with_template(&books.db, HYGIENIST_COLLEAGUE, "Hygienist", "hyg");
    let hygienist_entries = listed(&books, HYGIENIST_COLLEAGUE);
    let entry = one(&hygienist_entries, &finding_id);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
    assert!(one(&listed(&books, PRAKARI_ACTOR), &finding_id).undoable_by_reader);
}

#[test]
fn undoable_by_reader_is_true_for_another_user_who_holds_correct_any() {
    let books = charting();
    seat_colleague(&books);
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    let created = command_at(&books, "finding", &finding_id, 1);
    let colleague_entries = listed(&books, COLLEAGUE);
    let entry = one(&colleague_entries, &finding_id);
    assert!(entry.undoable_by_reader);
    assert_eq!(entry.undo_command_id.as_deref(), Some(created.as_str()));
}

#[test]
fn undoable_by_reader_is_false_on_the_next_building_day() {
    let mut books = charting();
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    assert!(one(&listed(&books, PRAKARI_ACTOR), &finding_id).undoable_by_reader);
    books
        .db
        .set_clock(clock_on_day_after(building_today(&books.db)));
    let authored = listed(&books, PRAKARI_ACTOR);
    let entry = one(&authored, &finding_id);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
}

#[test]
fn undoable_by_reader_is_false_after_a_revise_or_resolve_by_anyone() {
    let books = charting();
    seat_colleague(&books);
    let revised_by_colleague = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    clinical_corrections::revise_finding(
        &books.db,
        &request_by(COLLEAGUE, "revise", "revise"),
        &RevisedFinding {
            finding_id: &revised_by_colleague,
            finding_type: "existing_crown",
            observed_on: date("2026-10-21"),
            target: Some(tooth("3", None)),
            material: Some(Material::PorcelainCeramic),
            alloy: None,
            label: None,
            missing_reason: None,
            reason: "it was a crown on 3",
        },
    )
    .unwrap();
    let revised = command_at(&books, "finding", &revised_by_colleague, 2);
    let colleague_entries = listed(&books, COLLEAGUE);
    let colleague_view = one(&colleague_entries, &revised_by_colleague);
    assert!(!colleague_view.undoable_by_reader);
    assert!(colleague_view.undo_command_id.is_none());
    assert_eq!(colleague_view.command_id, revised);
    assert_eq!(colleague_view.kind, "existing_crown");
    assert_eq!(colleague_view.tooth.as_deref(), Some("3"));
    assert_eq!(colleague_view.surfaces, None);
    assert_eq!(colleague_view.material, Some(Material::PorcelainCeramic));
    assert_eq!(colleague_view.date, date("2026-10-21"));
    assert_eq!(colleague_view.status, "recorded");
    let author_entries = listed(&books, PRAKARI_ACTOR);
    let author_view = one(&author_entries, &revised_by_colleague);
    assert!(!author_view.undoable_by_reader);
    assert!(author_view.undo_command_id.is_none());
    let revised_by_author = record_id(
        &books,
        "own",
        &finding(&books, "caries", tooth("15", Some("O")), "2026-01-06"),
    );
    clinical_corrections::revise_finding(
        &books.db,
        &request("own-revise", "own-revise"),
        &RevisedFinding {
            finding_id: &revised_by_author,
            finding_type: "caries",
            observed_on: date("2026-01-06"),
            target: Some(tooth("15", Some("O"))),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            reason: "wording",
        },
    )
    .unwrap();
    assert!(!one(&listed(&books, PRAKARI_ACTOR), &revised_by_author).undoable_by_reader);
    let resolved_id = record_id(
        &books,
        "watch",
        &finding(&books, "caries", tooth("30", Some("O")), "2026-01-08"),
    );
    clinical_corrections::resolve_finding(
        &books.db,
        &request_by(COLLEAGUE, "resolve", "resolve"),
        &resolved_id,
        date("2026-11-01"),
        Some("restored"),
    )
    .unwrap();
    assert!(!one(&listed(&books, COLLEAGUE), &resolved_id).undoable_by_reader);
    assert!(
        one(&listed(&books, COLLEAGUE), &resolved_id)
            .undo_command_id
            .is_none()
    );
    assert!(!one(&listed(&books, PRAKARI_ACTOR), &resolved_id).undoable_by_reader);
    assert!(
        one(&listed(&books, PRAKARI_ACTOR), &resolved_id)
            .undo_command_id
            .is_none()
    );
}

#[test]
fn undoable_by_reader_is_false_when_the_same_day_procedure_charge_stands() {
    let books = charting();
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        RESTORATION_CODE,
        Some(PRACTICE_FEE),
    );
    let procedure = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        &today_text(&books),
    );
    let created = command_at(&books, "procedure", &procedure.procedure_id, 1);
    assert!(one(&listed(&books, PRAKARI_ACTOR), &procedure.procedure_id).undoable_by_reader);
    charges::post_charge(
        &books.db,
        &request("charge", "charge"),
        &procedure.procedure_id,
    )
    .unwrap();
    let charged = listed(&books, PRAKARI_ACTOR);
    let entry = one(&charged, &procedure.procedure_id);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
    assert!(matches!(
        clinical_refusal(clinical_corrections::undo(
            &books.db,
            &request("undo", "undo"),
            &created,
            "wrong tooth",
        )),
        ClinicalError::ProcedureHasPostedMoney
    ));
}

#[test]
fn undoable_by_reader_is_false_when_the_procedure_is_on_an_active_claim() {
    let books = charting();
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        RESTORATION_CODE,
        Some(PRACTICE_FEE),
    );
    let procedure = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("MO")),
        &today_text(&books),
    );
    claim_procedure(&books, &procedure.procedure_id);
    let claimed = listed(&books, PRAKARI_ACTOR);
    let entry = one(&claimed, &procedure.procedure_id);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
    let created = command_at(&books, "procedure", &procedure.procedure_id, 1);
    assert!(matches!(
        clinical_refusal(clinical_corrections::undo(
            &books.db,
            &request("undo", "undo"),
            &created,
            "wrong tooth",
        )),
        ClinicalError::ProcedureOnDraftClaim
    ));
}

#[test]
fn undoable_by_reader_is_false_when_a_deny_override_removes_chart_correct_own() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("14", Some("MO")), "2026-01-05"),
    );
    let created = command_at(&books, "finding", &finding_id, 1);
    assert!(one(&listed(&books, PRAKARI_ACTOR), &finding_id).undoable_by_reader);
    deny_chart_correct_own(&books);
    let denied = listed(&books, PRAKARI_ACTOR);
    let entry = one(&denied, &finding_id);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
    assert!(matches!(
        clinical_corrections::undo(
            &books.db,
            &request("undo", "undo"),
            &created,
            "charted by mistake",
        ),
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectOwn,
        })
    ));
}

fn clinical_refusal(outcome: Result<String, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn claim_procedure(books: &Books, procedure_id: &str) {
    const CARRIER: &str = "01JA00000000000000000001C1";
    const PLAN: &str = "01JA00000000000000000001C2";
    const COVERAGE: &str = "01JA00000000000000000001C3";
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) \
         VALUES (?1, ?2, ?3, 'PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &books.chart_id, PLAN, &books.person_id],
    );
    claims::create_claim(
        &books.db,
        &request("claim", "claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[procedure_id],
        },
    )
    .unwrap();
}

fn deny_chart_correct_own(books: &Books) {
    insert_override(
        &books.db,
        PRAKARI_ACTOR,
        Permission::ChartCorrectOwn,
        "deny",
        "restricted while under review",
        "2099-01-01T00:00:00Z",
        PRAKARI_ACTOR,
    );
}

#[test]
fn undoing_an_entry_drops_it_from_the_list_and_its_date_is_not_a_stop() {
    let books = charting();
    seat_colleague(&books);
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("2", Some("MOD")), "2026-01-02"),
    );
    let created = command_at(&books, "finding", &finding_id, 1);
    clinical_corrections::undo(
        &books.db,
        &request_by(COLLEAGUE, "undo", "undo"),
        &created,
        "charted by mistake",
    )
    .unwrap();
    assert!(
        listed(&books, PRAKARI_ACTOR)
            .iter()
            .all(|entry| entry.id != finding_id)
    );
    assert!(
        listed(&books, COLLEAGUE)
            .iter()
            .all(|entry| entry.id != finding_id)
    );
    assert_eq!(finding_status(&books, &finding_id), "entered_in_error");
    assert_ne!(command_at(&books, "finding", &finding_id, 2), created);
    assert!(
        stops_of(&books)
            .iter()
            .all(|stop| stop.date != date("2026-01-02"))
    );
}

#[test]
fn entering_the_only_entry_of_a_date_in_error_removes_that_stop() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "missing",
        &finding(&books, "missing", tooth("1", None), "2026-01-05"),
    );
    let procedure = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-03-03",
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("finding-error", "finding-error"),
        ClinicalStream::Finding(&finding_id),
        "wrong tooth",
    )
    .unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("procedure-error", "procedure-error"),
        ClinicalStream::Procedure(&procedure.procedure_id),
        "wrong tooth",
    )
    .unwrap();
    let stops = stops_of(&books);
    assert!(stops.iter().all(|stop| stop.date != date("2026-01-05")));
    assert!(stops.iter().all(|stop| stop.date != date("2026-03-03")));
    assert!(
        stops
            .iter()
            .any(|stop| stop.date == building_today(&books.db) && stop.pinned)
    );
}

#[test]
fn entering_one_entry_in_error_keeps_the_stop_when_another_entry_shares_the_date() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("2", Some("MOD")), "2026-02-01"),
    );
    let procedure = complete(
        &books,
        "restore",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-02-01",
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Finding(&finding_id),
        "wrong tooth",
    )
    .unwrap();
    assert!(
        stops_of(&books)
            .iter()
            .any(|stop| stop.date == date("2026-02-01") && !stop.pinned)
    );
    let entries = listed(&books, PRAKARI_ACTOR);
    assert!(entries.iter().all(|entry| entry.id != finding_id));
    assert!(
        entries
            .iter()
            .any(|entry| entry.id == procedure.procedure_id)
    );
}

#[test]
fn the_entries_list_omits_an_entered_in_error_entry() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("8", Some("O")), "2026-04-01"),
    );
    let kept = complete(
        &books,
        "kept",
        NO_EFFECT_CODE,
        tooth("19", None),
        "2026-04-02",
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Finding(&finding_id),
        "wrong tooth",
    )
    .unwrap();
    let entries = listed(&books, PRAKARI_ACTOR);
    assert!(entries.iter().all(|entry| entry.id != finding_id));
    assert!(entries.iter().any(|entry| entry.id == kept.procedure_id));
}

#[test]
fn timeline_stops_are_the_entry_dates_plus_one_pinned_today_with_no_duplicates() {
    let books = charting();
    let today = building_today(&books.db);
    let utc = books.db.now_utc().date();
    assert_ne!(today, utc);
    assert_eq!(
        stops_of(&books),
        vec![ChartStop {
            date: today,
            pinned: true,
        }]
    );
    record_id(
        &books,
        "missing",
        &finding(&books, "missing", tooth("1", None), "2026-01-05"),
    );
    complete(
        &books,
        "one",
        RESTORATION_CODE,
        tooth("14", Some("O")),
        "2026-02-01",
    );
    complete(
        &books,
        "two",
        RESTORATION_CODE,
        tooth("15", Some("O")),
        "2026-02-01",
    );
    record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("2", Some("MOD")), "2026-02-01"),
    );
    let with_entries = vec![
        ChartStop {
            date: date("2026-01-05"),
            pinned: false,
        },
        ChartStop {
            date: date("2026-02-01"),
            pinned: false,
        },
        ChartStop {
            date: today,
            pinned: true,
        },
    ];
    assert_eq!(stops_of(&books), with_entries);
    complete(
        &books,
        "today",
        RESTORATION_CODE,
        tooth("3", Some("O")),
        &today_text(&books),
    );
    assert_eq!(stops_of(&books), with_entries);
    assert!(!stops_of(&books).iter().any(|stop| stop.date == utc));
    assert!(
        !stops_of(&books)
            .iter()
            .any(|stop| stop.date == date("2026-06-15"))
    );
}

#[test]
fn a_resolved_finding_stays_on_the_list_under_its_observed_date() {
    let books = charting();
    seat_colleague(&books);
    let finding_id = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("30", Some("O")), "2026-01-08"),
    );
    clinical_corrections::resolve_finding(
        &books.db,
        &request_by(COLLEAGUE, "resolve", "resolve"),
        &finding_id,
        date("2026-11-01"),
        Some("restored"),
    )
    .unwrap();
    let resolved = command_at(&books, "finding", &finding_id, 2);
    let colleague_view = listed(&books, COLLEAGUE);
    let entry = one(&colleague_view, &finding_id);
    assert_eq!(entry.status, "resolved");
    assert_eq!(entry.date, date("2026-01-08"));
    assert_eq!(entry.command_id, resolved);
    assert!(!entry.undoable_by_reader);
    assert!(entry.undo_command_id.is_none());
    assert!(!one(&listed(&books, PRAKARI_ACTOR), &finding_id).undoable_by_reader);
    let stops = stops_of(&books);
    assert!(
        stops
            .iter()
            .any(|stop| stop.date == date("2026-01-08") && !stop.pinned)
    );
    assert!(!stops.iter().any(|stop| stop.date == date("2026-11-01")));
}

#[test]
fn a_completed_procedure_names_its_provider_and_a_finding_names_none() {
    let books = charting();
    let finding_id = record_id(
        &books,
        "caries-provider",
        &finding(&books, "caries", tooth("14", Some("O")), "2026-02-01"),
    );
    let procedure_id = complete(
        &books,
        "restore-provider",
        RESTORATION_CODE,
        tooth("14", Some("MO")),
        "2026-02-01",
    )
    .procedure_id;
    let entries = listed(&books, PRAKARI_ACTOR);
    let finding_entry = one(&entries, &finding_id);
    let procedure_entry = one(&entries, &procedure_id);
    assert_eq!(finding_entry.provider, None);
    assert_eq!(
        procedure_entry.provider.as_deref(),
        Some(named_provider(&books, PRAKARI_PROVIDER).as_str())
    );
    assert_eq!(procedure_entry.status, "completed");
    assert_eq!(
        finding_entry.position,
        creating_position(&books, "finding", &finding_id)
    );
    assert_eq!(
        procedure_entry.position,
        creating_position(&books, "procedure", &procedure_id)
    );
    assert!(finding_entry.position < procedure_entry.position);
}

#[test]
fn chart_entries_describe_each_procedure_and_finding_for_delete_matching() {
    let books = charting();
    let earlier_missing = record_id(
        &books,
        "missing-28",
        &finding(&books, "missing", tooth("28", None), "2026-01-05"),
    );
    let later_missing = record_id(
        &books,
        "missing-32",
        &finding(&books, "missing", tooth("32", None), "2026-01-05"),
    );
    let mut restoration = completion(
        &books,
        RESTORATION_CODE,
        tooth("14", Some("MO")),
        "2026-02-01",
        None,
    );
    restoration.material = Some(Material::Amalgam);
    let restoration_id =
        clinical::complete_procedure(&books.db, &request("restore", "restore"), &restoration)
            .unwrap()
            .procedure_id;
    let caries = record_id(
        &books,
        "caries",
        &finding(&books, "caries", tooth("2", Some("MOD")), "2026-02-01"),
    );
    let mut watch = finding(&books, "existing_other", tooth("8", None), "2026-03-01");
    watch.label = Some("watch");
    let watch_id = record_id(&books, "watch", &watch);
    let denture = record_id(
        &books,
        "denture",
        &finding(
            &books,
            "existing_denture_full",
            region("arch", "upper"),
            "2026-03-02",
        ),
    );
    let plain = complete(
        &books,
        "plain",
        NO_EFFECT_CODE,
        tooth("19", None),
        "2026-04-01",
    )
    .procedure_id;
    let version = save_plan(
        &books,
        "plan",
        &[PlannedItem {
            procedure_code_id: CROWN_CODE,
            phase: 1,
            target: Some(tooth("30", None)),
            material: None,
            alloy: None,
        }],
    );
    let plan_item = item_for_code(&books, &version, CROWN_CODE);
    let (other_patient, _) = new_patient(&books.db, "other", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let other_finding = clinical::record_finding(
        &books.db,
        &request("other-finding", "other-finding"),
        &RecordedFinding {
            chart_id: &other_chart,
            finding_type: "missing",
            observed_on: date("2024-05-05"),
            target: Some(tooth("1", None)),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .finding_id;
    let entries = listed(&books, PRAKARI_ACTOR);
    assert_eq!(
        entries,
        vec![
            shown(
                &books,
                Shape {
                    id: &earlier_missing,
                    stream: ChartEntryStream::Finding,
                    tooth: Some("28"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                    kind: "missing",
                    material: None,
                    label: "",
                    on: "2026-01-05",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &later_missing,
                    stream: ChartEntryStream::Finding,
                    tooth: Some("32"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                    kind: "missing",
                    material: None,
                    label: "",
                    on: "2026-01-05",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &caries,
                    stream: ChartEntryStream::Finding,
                    tooth: Some("2"),
                    surfaces: Some("MOD"),
                    region_kind: None,
                    region: None,
                    kind: "caries",
                    material: None,
                    label: "",
                    on: "2026-02-01",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &restoration_id,
                    stream: ChartEntryStream::Procedure,
                    tooth: Some("14"),
                    surfaces: Some("MO"),
                    region_kind: None,
                    region: None,
                    kind: "restoration",
                    material: Some(Material::Amalgam),
                    label: "T3001",
                    on: "2026-02-01",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &watch_id,
                    stream: ChartEntryStream::Finding,
                    tooth: Some("8"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                    kind: "existing_other",
                    material: None,
                    label: "watch",
                    on: "2026-03-01",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &denture,
                    stream: ChartEntryStream::Finding,
                    tooth: None,
                    surfaces: None,
                    region_kind: Some("arch"),
                    region: Some("upper"),
                    kind: "existing_denture_full",
                    material: None,
                    label: "",
                    on: "2026-03-02",
                },
            ),
            shown(
                &books,
                Shape {
                    id: &plain,
                    stream: ChartEntryStream::Procedure,
                    tooth: Some("19"),
                    surfaces: None,
                    region_kind: None,
                    region: None,
                    kind: "T3006",
                    material: None,
                    label: "T3006",
                    on: "2026-04-01",
                },
            ),
        ]
    );
    assert!(entries.iter().all(|entry| entry.id != plan_item));
    assert!(entries.iter().all(|entry| entry.id != other_finding));
    assert!(
        stops_of(&books)
            .iter()
            .all(|stop| stop.date != date("2024-05-05"))
    );
}

#[test]
fn each_chart_list_read_is_audited_once_against_the_chart_and_the_patient() {
    let books = charting();
    chart_state::chart_entries(&books.db, &READER, &books.chart_id).unwrap();
    chart_state::chart_entries(&books.db, &READER, &books.chart_id).unwrap();
    chart_state::chart_stops(&books.db, &READER, &books.chart_id).unwrap();
    let success = ReadAudit {
        outcome: "success".to_string(),
        target_table: "chart".to_string(),
        target_id: books.chart_id.clone(),
        patient_id: Some(books.patient_id.clone()),
        command_id: None,
    };
    assert_eq!(
        read_audits(&books, "chart_entries"),
        vec![success.clone(), success.clone()]
    );
    assert_eq!(read_audits(&books, "chart_stops"), vec![success]);
}

#[test]
fn an_unknown_chart_refuses_both_lists_and_writes_no_read_audit() {
    let books = charting();
    let entries = chart_state::chart_entries(&books.db, &READER, UNKNOWN_CHART);
    let stops = chart_state::chart_stops(&books.db, &READER, UNKNOWN_CHART);
    assert!(matches!(
        entries,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
    assert!(matches!(
        stops,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
    assert!(read_audits(&books, "chart_entries").is_empty());
    assert!(read_audits(&books, "chart_stops").is_empty());
}

#[test]
fn a_region_layer_carries_the_description_in_force_on_the_procedure_date() {
    let books = charting();
    execute(
        &books.db,
        "INSERT OR REPLACE INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2025, '2025-01-01', 'Scaling, old wording')",
        [NO_EFFECT_CODE],
    );
    execute(
        &books.db,
        "INSERT OR REPLACE INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', 'Scaling, new wording')",
        [NO_EFFECT_CODE],
    );
    let older = complete(
        &books,
        "older",
        NO_EFFECT_CODE,
        region("quadrant", "upper_left"),
        "2025-06-01",
    );
    let newer = complete(
        &books,
        "newer",
        NO_EFFECT_CODE,
        region("quadrant", "upper_right"),
        "2026-02-01",
    );
    let today = state(&books, &today_text(&books));
    assert_eq!(
        region_layers(&today, "quadrant", Some("upper_left")),
        [region_layer(
            described(SCALING, "Scaling, old wording"),
            Legend::Completed,
            procedure(&older.procedure_id)
        )]
    );
    assert_eq!(
        region_layers(&today, "quadrant", Some("upper_right")),
        [region_layer(
            described(SCALING, "Scaling, new wording"),
            Legend::Completed,
            procedure(&newer.procedure_id)
        )]
    );
}

const EXAM_CODE: &str = "01JA0000000000000000000471";
const BITEWINGS_CODE: &str = "01JA0000000000000000000472";
const UNMARKED_CODE: &str = "01JA0000000000000000000473";

type HistoryRow = (String, String, String, String);

fn mark_kind(books: &Books, code_id: &str, kind: &str) {
    execute(
        &books.db,
        "UPDATE procedurecode SET history_kind = ?2 WHERE id = ?1",
        [code_id, kind],
    );
}

fn history_books() -> Books {
    let books = books();
    insert_code(&books.db, EXAM_CODE, "T0010");
    insert_code(&books.db, BITEWINGS_CODE, "T0011");
    insert_code(&books.db, UNMARKED_CODE, "T0012");
    mark_kind(&books, CODE, "prophy");
    mark_kind(&books, EXAM_CODE, "exam");
    mark_kind(&books, BITEWINGS_CODE, "bitewings");
    books
}

fn set_description(books: &Books, code_id: &str, edition: i64, description: &str) {
    execute(
        &books.db,
        "UPDATE procedurecode_revision SET description = ?3 \
         WHERE procedure_code_id = ?1 AND edition = ?2",
        params![code_id, edition, description],
    );
}

fn history_rows(books: &Books, as_of: &str) -> Vec<HistoryRow> {
    state(books, as_of)
        .history_dates
        .into_iter()
        .map(|entry| {
            (
                entry.kind.as_str().to_string(),
                entry.service_date.to_string(),
                entry.code,
                entry.description,
            )
        })
        .collect()
}

fn history_row(kind: &str, on: &str, code: &str, description: &str) -> HistoryRow {
    (
        kind.to_string(),
        on.to_string(),
        code.to_string(),
        description.to_string(),
    )
}

#[test]
fn as_of_a_day_the_mouth_history_lists_that_days_latest_completed_procedure_of_the_kind() {
    let books = history_books();
    set_description(&books, CODE, 2025, "Cleaning wording 2025");
    set_description(&books, CODE, 2026, "Cleaning wording 2026");
    complete_on(
        &books.db,
        "early",
        &books.chart_id,
        CODE,
        date("2025-06-01"),
    );
    complete_on(&books.db, "late", &books.chart_id, CODE, date("2026-09-01"));
    assert_eq!(
        history_rows(&books, "2025-06-01"),
        [history_row(
            "prophy",
            "2025-06-01",
            "T0002",
            "Cleaning wording 2025"
        )]
    );
    assert_eq!(
        history_rows(&books, "2026-09-01"),
        [history_row(
            "prophy",
            "2026-09-01",
            "T0002",
            "Cleaning wording 2026"
        )]
    );
}

fn history_today(books: &Books) -> Vec<HistoryRow> {
    history_rows(books, &today_text(books))
}

#[test]
fn a_procedure_on_the_viewed_day_is_listed_and_one_dated_the_next_day_is_not() {
    let books = history_books();
    complete_on(
        &books.db,
        "on-day",
        &books.chart_id,
        CODE,
        date("2026-06-02"),
    );
    complete_on(
        &books.db,
        "next-day",
        &books.chart_id,
        CODE,
        date("2026-06-03"),
    );
    assert_eq!(
        history_rows(&books, "2026-06-02"),
        [history_row("prophy", "2026-06-02", "T0002", "T0002")]
    );
    assert_eq!(history_rows(&books, "2026-06-01"), Vec::<HistoryRow>::new());
}

#[test]
fn a_kind_whose_only_procedure_is_after_the_viewed_day_is_omitted() {
    let books = history_books();
    complete_on(
        &books.db,
        "prophy",
        &books.chart_id,
        CODE,
        date("2026-02-01"),
    );
    complete_on(
        &books.db,
        "exam",
        &books.chart_id,
        EXAM_CODE,
        date("2026-09-01"),
    );
    assert_eq!(
        history_rows(&books, "2026-03-01"),
        [history_row("prophy", "2026-02-01", "T0002", "T0002")]
    );
}

#[test]
fn history_dates_name_the_latest_completed_procedure_per_kind_and_omit_kinds_with_none() {
    let books = history_books();
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-02-01"));
    complete_on(&books.db, "new", &books.chart_id, CODE, date("2026-09-01"));
    complete_on(
        &books.db,
        "exam",
        &books.chart_id,
        EXAM_CODE,
        date("2026-05-05"),
    );
    assert_eq!(
        history_today(&books),
        [
            history_row("prophy", "2026-09-01", "T0002", "T0002"),
            history_row("exam", "2026-05-05", "T0010", "T0010"),
        ]
    );
}

#[test]
fn a_procedure_entered_in_error_no_longer_counts_toward_its_kind() {
    let books = history_books();
    complete_on(&books.db, "old", &books.chart_id, CODE, date("2026-02-01"));
    let mistaken = complete_on(&books.db, "new", &books.chart_id, CODE, date("2026-09-01"));
    clinical_corrections::enter_in_error(
        &books.db,
        &request("withdraw", "withdraw"),
        ClinicalStream::Procedure(&mistaken),
        "wrong chart",
    )
    .unwrap();
    assert_eq!(
        history_today(&books),
        [history_row("prophy", "2026-02-01", "T0002", "T0002")]
    );
}

#[test]
fn a_code_with_no_history_kind_adds_no_history_date() {
    let books = history_books();
    complete_on(
        &books.db,
        "unmarked",
        &books.chart_id,
        UNMARKED_CODE,
        date("2026-09-01"),
    );
    assert_eq!(history_today(&books), Vec::<HistoryRow>::new());
}

#[test]
fn history_dates_are_this_charts_own_not_another_patients() {
    let books = history_books();
    let (other_patient, _) = new_patient(&books.db, "other", "Bo", "Peep");
    let other_chart = office_chart(&books.db, &other_patient);
    complete_on(&books.db, "theirs", &other_chart, CODE, date("2026-10-01"));
    complete_on(
        &books.db,
        "theirs-exam",
        &other_chart,
        EXAM_CODE,
        date("2026-10-02"),
    );
    complete_on(&books.db, "mine", &books.chart_id, CODE, date("2026-02-10"));
    assert_eq!(
        history_today(&books),
        [history_row("prophy", "2026-02-10", "T0002", "T0002")]
    );
}

#[test]
fn history_dates_come_in_kind_order_not_date_order() {
    let books = history_books();
    complete_on(
        &books.db,
        "bwx",
        &books.chart_id,
        BITEWINGS_CODE,
        date("2026-10-01"),
    );
    complete_on(
        &books.db,
        "prophy",
        &books.chart_id,
        CODE,
        date("2026-03-01"),
    );
    complete_on(
        &books.db,
        "exam",
        &books.chart_id,
        EXAM_CODE,
        date("2026-06-01"),
    );
    assert_eq!(
        history_today(&books),
        [
            history_row("prophy", "2026-03-01", "T0002", "T0002"),
            history_row("exam", "2026-06-01", "T0010", "T0010"),
            history_row("bitewings", "2026-10-01", "T0011", "T0011"),
        ]
    );
}

#[test]
fn history_date_description_is_the_edition_in_force_on_the_service_date() {
    let books = history_books();
    set_description(&books, EXAM_CODE, 2025, "Exam 2025");
    set_description(&books, EXAM_CODE, 2026, "Exam 2026");
    complete_on(
        &books.db,
        "early",
        &books.chart_id,
        EXAM_CODE,
        date("2025-06-01"),
    );
    assert_eq!(
        history_today(&books),
        [history_row("exam", "2025-06-01", "T0010", "Exam 2025")]
    );
}

#[test]
fn history_dates_are_present_with_only_chart_view() {
    let books = history_books();
    complete_on(
        &books.db,
        "prophy",
        &books.chart_id,
        CODE,
        date("2026-03-01"),
    );
    let user_id = "01JA0000000000000000000078";
    insert_user(&books.db, user_id, "Chart Only");
    create_role(
        &books.db,
        "chart-only",
        "Chart only",
        &[Permission::ChartView],
    );
    assign_role(&books.db, user_id, "chart-only", None);
    let seen = chart_state::chart_state(
        &books.db,
        &Reader { user_id },
        &books.chart_id,
        date("2026-11-03"),
        None,
    )
    .unwrap();
    assert_eq!(seen.history_dates.len(), 1);
    assert_eq!(seen.history_dates[0].service_date, date("2026-03-01"));
    assert_eq!(seen.history_dates[0].kind.as_str(), "prophy");
    assert_eq!(seen.history_dates[0].code, "T0002");
    assert_eq!(seen.history_dates[0].description, "T0002");
}

#[test]
fn on_one_date_the_later_created_procedure_of_a_kind_names_the_code() {
    let books = history_books();
    mark_kind(&books, UNMARKED_CODE, "prophy");
    complete_on(
        &books.db,
        "first",
        &books.chart_id,
        UNMARKED_CODE,
        date("2026-09-01"),
    );
    complete_on(
        &books.db,
        "second",
        &books.chart_id,
        CODE,
        date("2026-09-01"),
    );
    assert_eq!(
        history_today(&books),
        [history_row("prophy", "2026-09-01", "T0002", "T0002")]
    );
    complete_on(
        &books.db,
        "third",
        &books.chart_id,
        UNMARKED_CODE,
        date("2026-09-01"),
    );
    assert_eq!(
        history_today(&books),
        [history_row("prophy", "2026-09-01", "T0012", "T0012")]
    );
}

#[test]
fn a_selected_plan_keeps_the_mouth_history_for_that_day() {
    let books = history_books();
    complete_on(
        &books.db,
        "prophy",
        &books.chart_id,
        CODE,
        date("2026-03-01"),
    );
    let version = save_plan(
        &books,
        "history-plan",
        &[PlannedItem {
            procedure_code_id: CODE,
            phase: 1,
            target: Some(tooth("14", None)),
            material: None,
            alloy: None,
        }],
    );
    let with_plan = chart_state::chart_state(
        &books.db,
        &READER,
        &books.chart_id,
        date("2026-11-03"),
        selected(&version, PlanView::Current),
    )
    .unwrap();
    let rows: Vec<HistoryRow> = with_plan
        .history_dates
        .into_iter()
        .map(|entry| {
            (
                entry.kind.as_str().to_string(),
                entry.service_date.to_string(),
                entry.code,
                entry.description,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [history_row("prophy", "2026-03-01", "T0002", "T0002")]
    );
    assert_eq!(rows, history_rows(&books, "2026-11-03"));
}
