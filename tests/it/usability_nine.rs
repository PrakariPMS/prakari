use std::collections::BTreeMap;

use crate::common::*;
use chrono::Duration;
use prakari::chart_state::{
    self, ChartState, Layer, PlanView, Presence, SelectedPlan, Surface, ToothState,
};
use prakari::clinical;
use prakari::clinical_corrections;
use prakari::db::Clock;
use prakari::finding_types::{AlloyGrade, Material, MissingReason};
use prakari::payloads::{CoreCommandPayload, PerioEntryPayload};
use prakari::perio::{self, PerioSite};
use prakari::plans;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Map, Value, json};

const FIXTURE: &str = include_str!("../fixtures/usability_nine.json");
const PLAN_LABEL: &str = "Quick line plan";
const ROUND_TRIP_HASH: &str = "hash";

#[derive(Deserialize)]
struct Fixture {
    ids: Ids,
    codes: BTreeMap<String, FixtureCode>,
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Ids {
    chart_id: String,
    provider_id: String,
    office_id: String,
}

#[derive(Deserialize)]
struct FixtureCode {
    id: String,
    code: String,
    treatment_area: String,
    chart_effect: String,
}

#[derive(Deserialize)]
struct Task {
    number: u8,
    variants: Vec<Variant>,
}

#[derive(Deserialize)]
struct Variant {
    name: String,
    setup: Vec<Step>,
    steps: Vec<Step>,
    chart_state_after_setup: Option<ChartFacts>,
    chart_state: Option<ChartFacts>,
    perio: Option<PerioFacts>,
}

#[derive(Deserialize)]
struct Step {
    payload: Value,
    #[serde(default)]
    binds: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ChartFacts {
    teeth: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct PerioFacts {
    site_count: usize,
    readings: Vec<ReadingGroup>,
}

#[derive(Deserialize)]
struct ReadingGroup {
    teeth: (u8, u8),
    sites: Vec<String>,
    depth_mm: Option<u8>,
    bleeding: bool,
}

fn fixture() -> Fixture {
    serde_json::from_str(FIXTURE).unwrap()
}

fn charted(fixture: &Fixture) -> Books {
    let books = books();
    for code in fixture.codes.values() {
        execute(
            &books.db,
            "INSERT INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                code.id,
                PRAKARI_PRACTICE,
                code.code,
                code.treatment_area,
                code.chart_effect
            ],
        );
        insert_code_editions(&books.db, &code.id, &code.code);
    }
    books
}

fn placeholders(books: &Books, ids: &Ids) -> BTreeMap<String, String> {
    BTreeMap::from([
        (ids.chart_id.clone(), books.chart_id.clone()),
        (ids.provider_id.clone(), PRAKARI_PROVIDER.to_string()),
        (ids.office_id.clone(), PRAKARI_OFFICE.to_string()),
    ])
}

fn substitute(value: &Value, names: &BTreeMap<String, String>) -> Value {
    match value {
        Value::String(text) => Value::String(names.get(text).unwrap_or(text).clone()),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| substitute(item, names)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, field)| (key.clone(), substitute(field, names)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn creating_command(books: &Books, stream_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_id = ?1 ORDER BY stream_seq LIMIT 1",
            [stream_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn run_command(
    books: &Books,
    key: &str,
    command: &CoreCommandPayload,
) -> BTreeMap<&'static str, String> {
    let request = request(key, ROUND_TRIP_HASH);
    let mut produced = BTreeMap::new();
    match command {
        CoreCommandPayload::RecordFinding { input } => {
            let recorded = clinical::record_finding(&books.db, &request, &input.as_core()).unwrap();
            produced.insert("command_id", creating_command(books, &recorded.finding_id));
            produced.insert("finding_id", recorded.finding_id);
        }
        CoreCommandPayload::PlanItems { items } => {
            let items: Vec<_> = items.iter().map(|item| item.as_core()).collect();
            let saved = plans::add_chart_plan_items(
                &books.db,
                &request,
                &books.chart_id,
                PLAN_LABEL,
                &items,
            )
            .unwrap();
            produced.insert("version_id", saved.version_id);
        }
        CoreCommandPayload::RecordCompletedProcedure { input }
        | CoreCommandPayload::CompleteProcedure { input } => {
            let completed =
                clinical::complete_procedure(&books.db, &request, &input.as_core()).unwrap();
            produced.insert(
                "command_id",
                creating_command(books, &completed.procedure_id),
            );
            produced.insert("procedure_id", completed.procedure_id);
        }
        CoreCommandPayload::RecordPerioExam { input } => {
            let entries = PerioEntryPayload::all_as_core(&input.entries);
            let exam_id =
                perio::record_perio_exam(&books.db, &request, &input.as_core(&entries)).unwrap();
            produced.insert("exam_id", exam_id);
        }
        CoreCommandPayload::RecordPerioReadings { input } => {
            let entries = PerioEntryPayload::all_as_core(&input.entries);
            let exam_id =
                perio::record_perio_readings(&books.db, &request, &input.as_core(&entries))
                    .unwrap();
            produced.insert("exam_id", exam_id);
        }
        CoreCommandPayload::AddPerioReadings {
            exam_id, entries, ..
        } => {
            perio::add_perio_readings(
                &books.db,
                &request,
                exam_id,
                &PerioEntryPayload::all_as_core(entries),
            )
            .unwrap();
        }
        CoreCommandPayload::RevisePerioExam {
            exam_id,
            entries,
            reason,
        } => {
            perio::revise_perio_exam(
                &books.db,
                &request,
                &perio::RevisedPerioExam {
                    exam_id,
                    entries: &PerioEntryPayload::all_as_core(entries),
                    reason,
                },
            )
            .unwrap();
        }
        CoreCommandPayload::StagePerioExam {
            exam_id,
            stage,
            grade,
        } => {
            perio::stage_perio_exam(&books.db, &request, exam_id, *stage, grade.as_core()).unwrap();
        }
        CoreCommandPayload::FinishPerioExam {
            exam_id,
            acknowledge_incomplete,
        } => {
            perio::finish_perio_exam(&books.db, &request, exam_id, *acknowledge_incomplete)
                .unwrap();
        }
        CoreCommandPayload::RecordBoneLoss {
            exam_id,
            bone_loss_pct,
        } => {
            perio::record_bone_loss(&books.db, &request, exam_id, *bone_loss_pct).unwrap();
        }
        CoreCommandPayload::ReviseMissingReason {
            finding_id,
            procedure_id,
            missing_reason,
            reason,
        } => {
            clinical_corrections::revise_missing_reason(
                &books.db,
                &request,
                finding_id.as_deref(),
                procedure_id.as_deref(),
                *missing_reason,
                reason,
            )
            .unwrap();
        }
        CoreCommandPayload::Undo {
            undone_command_id,
            reason,
        } => {
            clinical_corrections::undo(&books.db, &request, undone_command_id, reason).unwrap();
        }
        CoreCommandPayload::EnterInError { stream, reason } => {
            clinical_corrections::enter_in_error(&books.db, &request, stream.as_core(), reason)
                .unwrap();
        }
        CoreCommandPayload::ReviseProcedure {
            procedure_id,
            code,
            target,
            reason,
        } => {
            clinical_corrections::revise_procedure_target(
                &books.db,
                &request,
                procedure_id,
                code.as_deref(),
                target.as_core(),
                reason,
            )
            .unwrap();
        }
        CoreCommandPayload::SetShowPrimaryTeeth { .. }
        | CoreCommandPayload::UndoShowPrimaryTeeth { .. } => {
            panic!("the usability fixture does not set primary teeth");
        }
        CoreCommandPayload::AddNoteRevision { .. } | CoreCommandPayload::SignNote { .. } => {
            panic!("the usability fixture does not write notes");
        }
        CoreCommandPayload::AcceptPlanItem { .. }
        | CoreCommandPayload::DeclinePlanItem { .. }
        | CoreCommandPayload::SetPlanItemReferred { .. }
        | CoreCommandPayload::SetPlanPhaseTarget { .. }
        | CoreCommandPayload::LinkPlanAlternatives { .. } => {
            panic!("the usability fixture does not decide plan items");
        }
        CoreCommandPayload::RecordHistory { .. }
        | CoreCommandPayload::ReviseHistory { .. }
        | CoreCommandPayload::HistoryEnteredInError { .. }
        | CoreCommandPayload::HistoryInactivated { .. }
        | CoreCommandPayload::PremedTaken { .. }
        | CoreCommandPayload::NoKnownAllergies { .. }
        | CoreCommandPayload::ReviewHistory { .. }
        | CoreCommandPayload::AcknowledgeHistory { .. } => {
            panic!("the usability fixture does not record medical history");
        }
        CoreCommandPayload::SendLabCase { .. }
        | CoreCommandPayload::AdvanceLabCase { .. }
        | CoreCommandPayload::ReceiveLabCase { .. }
        | CoreCommandPayload::RecordLabInvoice { .. }
        | CoreCommandPayload::LinkLabCaseVisit { .. } => {
            panic!("the usability fixture does not send lab cases");
        }
        CoreCommandPayload::RegisterDocument { .. } => {
            panic!("the usability fixture does not register documents");
        }
        CoreCommandPayload::CarryForwardPerioExam { .. } => {
            panic!("the usability fixture does not carry exams forward");
        }
    }
    produced
}

struct Run<'a> {
    books: &'a mut Books,
    names: BTreeMap<String, String>,
    variant: &'a str,
    ran: usize,
    plan_version: Option<String>,
}

impl Run<'_> {
    fn step(&mut self, step: &Step) {
        let wire = substitute(&step.payload, &self.names);
        let command: CoreCommandPayload = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&command).unwrap(),
            wire,
            "{}: the DTOs drop or rename part of the payload",
            self.variant
        );
        self.ran += 1;
        self.books.db.set_clock(Clock::Fixed(
            local_evening_of_service_date_when_utc_is_already_the_next_day()
                + Duration::seconds(self.ran as i64),
        ));
        let key = format!("{}-{}", self.variant, self.ran);
        let produced = run_command(self.books, &key, &command);
        for (kind, placeholder) in &step.binds {
            self.names
                .insert(placeholder.clone(), produced[kind.as_str()].clone());
        }
        if let Some(version_id) = produced.get("version_id") {
            self.plan_version = Some(version_id.clone());
        }
    }

    fn chart_state(&self) -> ChartState {
        let books = &*self.books;
        let selected = self.plan_version.as_deref().map(|version_id| SelectedPlan {
            version_id,
            view: PlanView::Current,
        });
        chart_state::chart_state(
            &books.db,
            &READER,
            &books.chart_id,
            building_today(&books.db),
            selected,
        )
        .unwrap()
    }
}

fn snake(debug: &str) -> String {
    let mut text = String::new();
    for (index, letter) in debug.chars().enumerate() {
        if letter.is_uppercase() && index > 0 {
            text.push('_');
        }
        text.extend(letter.to_lowercase());
    }
    text
}

fn layer_facts(layer: &Layer) -> Value {
    json!({
        "kind": snake(&format!("{:?}", layer.kind)),
        "legend": snake(&format!("{:?}", layer.legend)),
        "material": layer.material.map(|material| material.as_str()),
        "alloy": layer.alloy.map(|alloy| alloy.as_str()),
    })
}

fn tooth_facts(tooth: &ToothState) -> Value {
    let (presence, missing_reason) = match tooth.presence {
        Presence::Missing { reason } => ("missing", reason.map(|reason| reason.as_str())),
        Presence::Erupted => ("erupted", None),
        Presence::Unerupted { .. } => ("unerupted", None),
        Presence::Implant => ("implant", None),
        Presence::Pontic => ("pontic", None),
    };
    let surfaces: Map<String, Value> = Surface::ALL
        .into_iter()
        .filter(|surface| !tooth.surface(*surface).is_empty())
        .map(|surface| {
            let layers: Vec<Value> = tooth.surface(surface).iter().map(layer_facts).collect();
            (snake(&format!("{surface:?}")), Value::Array(layers))
        })
        .collect();
    json!({
        "presence": presence,
        "missing_reason": missing_reason,
        "layers": tooth.layers.iter().map(layer_facts).collect::<Vec<_>>(),
        "surfaces": surfaces,
    })
}

fn blank_tooth() -> Value {
    json!({"presence": "erupted", "missing_reason": null, "layers": [], "surfaces": {}})
}

fn is_permanent(designation: &str) -> bool {
    designation.parse::<u8>().is_ok()
}

fn assert_chart_facts(state: &ChartState, facts: &ChartFacts, context: &str) {
    for tooth in state
        .teeth
        .iter()
        .filter(|tooth| is_permanent(&tooth.tooth))
    {
        let expected = facts
            .teeth
            .get(&tooth.tooth)
            .cloned()
            .unwrap_or_else(blank_tooth);
        assert_eq!(
            tooth_facts(tooth),
            expected,
            "{context}: tooth {}",
            tooth.tooth
        );
    }
    for designation in facts.teeth.keys() {
        assert!(
            state.tooth(designation).is_some(),
            "{context}: tooth {designation} is not in the chart state"
        );
    }
}

fn assert_perio_facts(books: &Books, facts: &PerioFacts, context: &str) {
    let exam = perio::current_perio_exam(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap()
        .exam;
    let actual: BTreeMap<(u8, &str), (Option<u8>, bool)> = exam
        .sites
        .iter()
        .map(|reading| {
            (
                (reading.tooth, reading.site.as_str()),
                (reading.depth_mm, reading.bleeding),
            )
        })
        .collect();
    let mut expected = BTreeMap::new();
    for group in &facts.readings {
        for tooth in group.teeth.0..=group.teeth.1 {
            for site in &group.sites {
                expected.insert((tooth, site.as_str()), (group.depth_mm, group.bleeding));
            }
        }
    }
    assert_eq!(
        expected.len(),
        facts.site_count,
        "{context}: fixture site count"
    );
    assert_eq!(actual, expected, "{context}: perio sites");
}

fn run_variant(fixture: &Fixture, variant: &Variant) {
    let mut books = charted(fixture);
    let names = placeholders(&books, &fixture.ids);
    let mut run = Run {
        books: &mut books,
        names,
        variant: &variant.name,
        ran: 0,
        plan_version: None,
    };
    for step in &variant.setup {
        run.step(step);
    }
    if let Some(facts) = &variant.chart_state_after_setup {
        assert_chart_facts(&run.chart_state(), facts, &variant.name);
    }
    for step in &variant.steps {
        run.step(step);
    }
    if let Some(facts) = &variant.chart_state {
        assert_chart_facts(&run.chart_state(), facts, &variant.name);
    }
    if let Some(facts) = &variant.perio {
        assert_perio_facts(&books, facts, &variant.name);
    }
}

fn run_task(number: u8) {
    let fixture = fixture();
    let task = fixture
        .tasks
        .iter()
        .find(|task| task.number == number)
        .unwrap();
    assert!(!task.variants.is_empty());
    for variant in &task.variants {
        run_variant(&fixture, variant);
    }
}

#[test]
fn the_fixture_holds_each_of_the_nine_tasks_once() {
    let numbers: Vec<u8> = fixture().tasks.iter().map(|task| task.number).collect();
    assert_eq!(numbers, (1..=9).collect::<Vec<u8>>());
}

#[test]
fn recording_tooth_28_as_missing_is_the_same_command_for_both_quick_lines() {
    run_task(1);
}

#[test]
fn mod_caries_on_tooth_2_is_a_condition_on_three_surfaces() {
    run_task(2);
}

#[test]
fn existing_mo_amalgam_on_tooth_14_is_on_two_surfaces() {
    run_task(3);
}

#[test]
fn existing_pfm_crown_on_tooth_19_covers_the_whole_tooth() {
    run_task(4);
}

#[test]
fn proposed_root_canal_on_tooth_18_shows_in_the_selected_plan() {
    run_task(5);
}

#[test]
fn proposed_pfm_bridge_plans_two_retainers_and_a_pontic_with_one_alloy() {
    run_task(6);
}

#[test]
fn two_millimetre_pocket_depths_on_teeth_1_to_8_fill_forty_eight_sites() {
    run_task(7);
}

#[test]
fn buccal_bleeding_on_tooth_12_flags_three_sites_and_no_depth() {
    run_task(8);
}

#[test]
fn deleting_the_mo_amalgam_undoes_the_last_entry_and_enters_an_older_one_in_error() {
    run_task(9);
}

fn completing_the_planned_item_with(command: &str) {
    let fixture = fixture();
    let mut books = charted(&fixture);
    let names = placeholders(&books, &fixture.ids);
    let mut run = Run {
        books: &mut books,
        names,
        variant: "done",
        ran: 0,
        plan_version: None,
    };
    let planned = &fixture.tasks[4].variants[0].steps[0];
    run.step(planned);
    let version_id = run.plan_version.clone().unwrap();
    let item_id: String = run
        .books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    run.names.insert("PI1".to_string(), item_id);
    let target = json!({
        "numbering_system": "universal", "tooth": "18", "surfaces": null,
        "region_kind": null, "region": null
    });
    let done = Step {
        payload: json!({
            "command": command,
            "input": {
                "chart_id": fixture.ids.chart_id,
                "procedure_code_id": fixture.codes["root_canal"].id,
                "service_date": "2026-11-03",
                "provider_id": fixture.ids.provider_id,
                "office_id": fixture.ids.office_id,
                "target": target,
                "plan_item_id": "PI1",
                "material": null,
                "alloy": null
            }
        }),
        binds: BTreeMap::from([("procedure_id".to_string(), "P1".to_string())]),
    };
    run.step(&done);
    let linked_item: String = run
        .books
        .db
        .conn()
        .query_row(
            "SELECT plan_item_id FROM procedure_plan_item WHERE procedure_id = ?1",
            [&run.names["P1"]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked_item, run.names["PI1"]);
    let status: String = run
        .books
        .db
        .conn()
        .query_row(
            "SELECT status FROM procedure WHERE id = ?1",
            [&run.names["P1"]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "completed");
    let state = run.chart_state();
    let root_canal = tooth_facts(state.tooth("18").unwrap());
    assert_eq!(root_canal["layers"][0]["legend"], "completed");
    assert_eq!(root_canal["layers"].as_array().unwrap().len(), 1);
}

#[test]
fn a_done_line_completes_the_planned_item_it_names() {
    completing_the_planned_item_with("record_completed_procedure");
}

#[test]
fn a_complete_procedure_payload_completes_the_planned_item_it_names() {
    completing_the_planned_item_with("complete_procedure");
}

#[test]
fn enum_wire_names_equal_their_as_str_names() {
    fn wire<T: serde::Serialize>(value: T) -> String {
        serde_json::to_value(value)
            .unwrap()
            .as_str()
            .unwrap()
            .to_string()
    }
    for material in Material::ALL {
        assert_eq!(wire(material), material.as_str());
    }
    for alloy in AlloyGrade::ALL {
        assert_eq!(wire(alloy), alloy.as_str());
    }
    for reason in [
        MissingReason::Extracted,
        MissingReason::Congenital,
        MissingReason::Exfoliated,
        MissingReason::Unknown,
    ] {
        assert_eq!(wire(reason), reason.as_str());
    }
    for site in PerioSite::ALL {
        assert_eq!(wire(site), site.as_str());
    }
}
