use std::collections::{BTreeMap, BTreeSet};

use api::app::{AppState, Mode, router};
use api::payload::{BasisKindPayload, BasisPayload};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson, NewResponsibleParty};
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tower::ServiceExt;

const FIXTURE: &str = include_str!("../../../tests/fixtures/usability_nine.json");
const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const CLINICIAN: &str = "01JA0000000000000000000010";
const FRONT_DESK: &str = "01JA0000000000000000000011";
const HYGIENIST: &str = "01JA0000000000000000000012";
const PROVIDER: &str = "01JA0000000000000000000030";
const OTHER_BUILDING: &str = "01JA0000000000000000000004";
const OTHER_OFFICE: &str = "01JA0000000000000000000005";
const LIMITED_READER: &str = "01JA0000000000000000000013";
const CHART_ONLY: &str = "01JA0000000000000000000014";
const LIMITED_ROLE: &str = "01JA00000000000000000000A1";
const CHART_ONLY_ROLE: &str = "01JA00000000000000000000A2";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FE";
const RESTORATION: &str = "fx-restoration";
const TWO_SURFACE: &str = "fx-two-surface";
const SERVICE_DAY: &str = "2026-11-03";
const CHARGE_SCHEDULE: &str = "01JA0000000000000000000150";
const CHARGE_RECEIVABLE: &str = "01JA0000000000000000000111";
const CHARGE_PRODUCTION: &str = "01JA0000000000000000000112";

struct Reply {
    status: StatusCode,
    set_cookie: Option<String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Office {
    app: Router,
    store: Store,
    chart_id: String,
    patient_id: String,
}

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

fn chart_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

macro_rules! execute {
    ($db:expr, $sql:expr, $params:expr $(,)?) => {
        $db.conn().execute($sql, $params).unwrap()
    };
}

fn assign(db: &Db, user_id: &str, template_key: &str) {
    execute!(
        db,
        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
         SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = ?2",
        (user_id, template_key),
    );
}

fn insert_codes(db: &Db, codes: &BTreeMap<String, FixtureCode>) {
    for code in codes.values() {
        execute!(
            db,
            "INSERT INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (
                &code.id,
                PRACTICE,
                &code.code,
                &code.treatment_area,
                &code.chart_effect,
            ),
        );
        execute!(
            db,
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, 2026, '2026-01-01', ?2)",
            (&code.id, &code.code),
        );
    }
}

fn open_chart(db: &Db, key: &str, first_name: &str) -> (String, String) {
    let person_id = patients::create_person(
        db,
        &prakari::commands::CommandRequest {
            user_id: CLINICIAN,
            idempotency_key: key,
            request_hash: key,
        },
        &NewPerson {
            first_name,
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_key = format!("{key}-patient");
    let patient_id = patients::create_patient(
        db,
        &prakari::commands::CommandRequest {
            user_id: CLINICIAN,
            idempotency_key: &patient_key,
            request_hash: &patient_key,
        },
        &NewPatient {
            person_id: &person_id,
            practice_id: PRACTICE,
            home_office_id: OFFICE,
        },
    )
    .unwrap();
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    (chart_id, patient_id)
}

fn prepare(db: &Db, codes: &BTreeMap<String, FixtureCode>) -> (String, String) {
    execute!(
        db,
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
        [PRACTICE],
    );
    execute!(
        db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
        [BUILDING],
    );
    execute!(
        db,
        "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
        (OFFICE, PRACTICE, BUILDING),
    );
    execute!(
        db,
        "INSERT INTO user (id, name) VALUES (?1, 'Dr. Grace')",
        [CLINICIAN],
    );
    execute!(
        db,
        "INSERT INTO user (id, name) VALUES (?1, 'Front Desk')",
        [FRONT_DESK],
    );
    assign(db, CLINICIAN, "dds");
    assign(db, FRONT_DESK, "fd");
    execute!(
        db,
        "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Dr. Grace')",
        (PROVIDER, PRACTICE),
    );
    insert_codes(db, codes);
    open_chart(db, "person", "Ada")
}

async fn office() -> Office {
    let codes = fixture().codes;
    let store = Store::spawn(Db::create_prakari_in_memory(chart_clock()).unwrap());
    let (chart_id, patient_id) = store.call(move |db| prepare(db, &codes)).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office {
        app,
        store,
        chart_id,
        patient_id,
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|value| value.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        set_cookie,
        body,
    }
}

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap()
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .set_cookie
        .as_deref()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn post_json(path: &str, cookie: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn commands_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/commands")
}

fn state_path(chart_id: &str, plan_version: Option<&str>) -> String {
    match plan_version {
        Some(version) => {
            format!("/api/charts/{chart_id}/state?plan_version_id={version}&plan_view=current")
        }
        None => format!("/api/charts/{chart_id}/state"),
    }
}

fn perio_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio")
}

async fn current_plan_codes(store: &Store) -> Vec<String> {
    store
        .call(|db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT item.procedure_code_id \
                     FROM treatment_plan_item item \
                     JOIN treatment_plan_version version ON version.id = item.version_id \
                     JOIN chart_event added ON added.id = ( \
                       SELECT candidate.id FROM chart_event candidate \
                       WHERE candidate.stream_type = 'treatment_plan' \
                         AND candidate.stream_id = version.plan_id \
                         AND candidate.type = 'item_added' \
                         AND json_extract(candidate.payload, '$.item_id') = item.id \
                         AND json_extract(candidate.payload, '$.version_id') = item.version_id \
                       ORDER BY candidate.position DESC \
                       LIMIT 1) \
                     WHERE version.status = 'current' \
                     ORDER BY item.phase, added.position",
                )
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<Vec<String>, _>>()
                .unwrap()
        })
        .await
        .unwrap()
}

fn plan_item(code_id: &str) -> Value {
    json!({
        "command": "plan_items",
        "items": [{
            "procedure_code_id": code_id,
            "phase": 1,
            "target": null,
            "material": null,
            "alloy": null,
        }]
    })
}

async fn count(store: &Store, sql: &str) -> i64 {
    let sql = sql.to_string();
    store
        .call(move |db| db.conn().query_row(&sql, [], |row| row.get(0)).unwrap())
        .await
        .unwrap()
}

async fn command_result(store: &Store, command_id: &str) -> String {
    let command_id = command_id.to_string();
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT result FROM command WHERE id = ?1",
                    [&command_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn text(store: &Store, sql: &str, id: &str) -> String {
    let sql = sql.to_string();
    let id = id.to_string();
    store
        .call(move |db| db.conn().query_row(&sql, [&id], |row| row.get(0)).unwrap())
        .await
        .unwrap()
}

async fn audits(
    store: &Store,
    user_id: &str,
    action: &str,
) -> Vec<(String, Option<String>, String, Option<String>)> {
    let user_id = user_id.to_string();
    let action = action.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome, permission, target_table, patient_id \
                     FROM audit_event WHERE user_id = ?1 AND action = ?2 ORDER BY position",
                )
                .unwrap();
            statement
                .query_map((&user_id, &action), |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

const STORED_TABLES: [&str; 9] = [
    "audit_event",
    "chart_event",
    "command",
    "finding",
    "journal_entry",
    "journal_line",
    "perio_exam",
    "perio_site",
    "procedure",
];

async fn stored_rows(store: &Store) -> BTreeMap<&'static str, i64> {
    let mut rows = BTreeMap::new();
    for table in STORED_TABLES {
        rows.insert(
            table,
            count(store, &format!("SELECT COUNT(*) FROM {table}")).await,
        );
    }
    rows
}

async fn another_chart(office: &Office) -> String {
    office
        .store
        .call(|db| open_chart(db, "other-person", "Grace").0)
        .await
        .unwrap()
}

fn assert_chart_mismatch(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "chart_mismatch");
    assert_eq!(
        reply.json()["message"],
        "This entry belongs to another chart. Open that chart to change it."
    );
}

fn placeholders(chart_id: &str, ids: &Ids) -> BTreeMap<String, String> {
    BTreeMap::from([
        (ids.chart_id.clone(), chart_id.to_string()),
        (ids.provider_id.clone(), PROVIDER.to_string()),
        (ids.office_id.clone(), OFFICE.to_string()),
    ])
}

fn substitute(value: &Value, names: &BTreeMap<String, String>) -> Value {
    match value {
        Value::String(text) => {
            Value::String(names.get(text).cloned().unwrap_or_else(|| text.clone()))
        }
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

fn layer_facts(layer: &Value) -> Value {
    json!({
        "kind": layer["kind"],
        "legend": layer["legend"],
        "material": layer["material"],
        "alloy": layer["alloy"],
    })
}

fn tooth_facts(tooth: &Value) -> Value {
    let (presence, missing_reason) = match tooth["presence"]["kind"].as_str() {
        Some("missing") => ("missing", tooth["presence"]["reason"].clone()),
        Some("erupted") => ("erupted", Value::Null),
        Some("unerupted") => ("unerupted", Value::Null),
        Some("implant") => ("implant", Value::Null),
        Some("pontic") => ("pontic", Value::Null),
        other => panic!("presence {other:?}"),
    };
    let mut surfaces = Map::new();
    for (name, layers) in tooth["surfaces"].as_object().unwrap() {
        let layers = layers.as_array().unwrap();
        if !layers.is_empty() {
            surfaces.insert(
                name.clone(),
                Value::Array(layers.iter().map(layer_facts).collect()),
            );
        }
    }
    json!({
        "presence": presence,
        "missing_reason": missing_reason,
        "layers": tooth["layers"].as_array().unwrap().iter().map(layer_facts).collect::<Vec<_>>(),
        "surfaces": surfaces,
    })
}

fn blank_tooth() -> Value {
    json!({
        "presence": "erupted",
        "missing_reason": null,
        "layers": [],
        "surfaces": {},
    })
}

fn is_permanent(designation: &str) -> bool {
    designation.parse::<u8>().is_ok()
}

fn assert_chart_facts(state: &Value, facts: &ChartFacts, context: &str) {
    let teeth = state["teeth"].as_array().unwrap();
    for tooth in teeth
        .iter()
        .filter(|tooth| is_permanent(tooth["tooth"].as_str().unwrap()))
    {
        let designation = tooth["tooth"].as_str().unwrap();
        let expected = facts
            .teeth
            .get(designation)
            .cloned()
            .unwrap_or_else(blank_tooth);
        assert_eq!(
            tooth_facts(tooth),
            expected,
            "{context}: tooth {designation}"
        );
    }
    let present: BTreeSet<&str> = teeth
        .iter()
        .map(|tooth| tooth["tooth"].as_str().unwrap())
        .collect();
    for designation in facts.teeth.keys() {
        assert!(
            present.contains(designation.as_str()),
            "{context}: tooth {designation} is not in the chart state"
        );
    }
}

fn assert_perio_facts(exam: &Value, facts: &PerioFacts, context: &str) {
    let mut actual = BTreeMap::new();
    for reading in exam["sites"].as_array().unwrap() {
        actual.insert(
            (
                reading["tooth"].as_u64().unwrap(),
                reading["site"].as_str().unwrap().to_string(),
            ),
            (
                reading["depth_mm"].as_u64(),
                reading["bleeding"].as_bool().unwrap(),
            ),
        );
    }
    let mut expected = BTreeMap::new();
    for group in &facts.readings {
        for tooth in group.teeth.0..=group.teeth.1 {
            for site in &group.sites {
                expected.insert(
                    (u64::from(tooth), site.clone()),
                    (group.depth_mm.map(u64::from), group.bleeding),
                );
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

fn expect_undoable(command: &Value) -> bool {
    match command["command"].as_str() {
        Some(
            "record_finding"
            | "record_completed_procedure"
            | "complete_procedure"
            | "record_perio_exam"
            | "record_perio_readings"
            | "add_perio_readings"
            | "plan_items"
            | "set_show_primary_teeth",
        ) => true,
        Some("undo" | "enter_in_error" | "undo_show_primary_teeth") => false,
        other => panic!("command {other:?}"),
    }
}

struct Run {
    office: Office,
    cookie: String,
    names: BTreeMap<String, String>,
    variant: String,
    ran: usize,
    plan_version: Option<String>,
}

impl Run {
    async fn step(&mut self, step: &Step) {
        let wire = substitute(&step.payload, &self.names);
        self.ran += 1;
        let key = format!("{}-{}", self.variant, self.ran);
        let reply = send(
            &self.office.app,
            post_json(
                &commands_path(&self.office.chart_id),
                &self.cookie,
                &json!({ "idempotency_key": key, "commands": [wire] }),
            ),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{}: {}",
            self.variant,
            String::from_utf8_lossy(&reply.body)
        );
        let body = reply.json();
        assert_eq!(body["undoable"], expect_undoable(&wire), "{}", self.variant);
        assert!(
            body["warnings"].as_array().unwrap().is_empty(),
            "{}",
            self.variant
        );
        let command_id = body["command_id"].as_str().unwrap().to_string();
        let result = command_result(&self.office.store, &command_id).await;
        for (kind, placeholder) in &step.binds {
            let value = match kind.as_str() {
                "command_id" => command_id.clone(),
                "finding_id" | "procedure_id" | "exam_id" | "version_id" => result.clone(),
                other => panic!("{other}"),
            };
            self.names.insert(placeholder.clone(), value);
        }
        if wire["command"] == "plan_items" {
            self.plan_version = Some(result);
        }
    }

    async fn chart_state(&self) -> Value {
        let reply = send(
            &self.office.app,
            get(
                &state_path(&self.office.chart_id, self.plan_version.as_deref()),
                &self.cookie,
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", self.variant);
        reply.json()
    }

    async fn perio(&self) -> Value {
        let reply = send(
            &self.office.app,
            get(&perio_path(&self.office.chart_id), &self.cookie),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", self.variant);
        reply.json()
    }
}

async fn run_variant(fixture: &Fixture, variant: &Variant) {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let names = placeholders(&office.chart_id, &fixture.ids);
    let mut run = Run {
        office,
        cookie,
        names,
        variant: variant.name.clone(),
        ran: 0,
        plan_version: None,
    };
    for step in &variant.setup {
        run.step(step).await;
    }
    if let Some(facts) = &variant.chart_state_after_setup {
        assert_chart_facts(&run.chart_state().await, facts, &variant.name);
    }
    for step in &variant.steps {
        run.step(step).await;
    }
    if let Some(facts) = &variant.chart_state {
        assert_chart_facts(&run.chart_state().await, facts, &variant.name);
    } else {
        assert_chart_facts(
            &run.chart_state().await,
            &ChartFacts {
                teeth: BTreeMap::new(),
            },
            &variant.name,
        );
    }
    if let Some(facts) = &variant.perio {
        assert_perio_facts(&run.perio().await, facts, &variant.name);
    }
}

async fn run_task(number: u8) {
    let fixture = fixture();
    let task = fixture
        .tasks
        .iter()
        .find(|task| task.number == number)
        .unwrap();
    assert!(!task.variants.is_empty());
    for variant in &task.variants {
        run_variant(&fixture, variant).await;
    }
}

fn target(tooth: &str, surfaces: Option<&str>) -> Value {
    json!({
        "numbering_system": "universal",
        "tooth": tooth,
        "surfaces": surfaces,
        "region_kind": null,
        "region": null,
    })
}

fn finding(chart_id: &str, finding_type: &str, tooth: &str, surfaces: Option<&str>) -> Value {
    json!({
        "command": "record_finding",
        "input": {
            "chart_id": chart_id,
            "finding_type": finding_type,
            "observed_on": SERVICE_DAY,
            "target": target(tooth, surfaces),
            "material": null,
            "alloy": null,
            "label": null,
            "missing_reason": null,
        }
    })
}

fn completed(command: &str, chart_id: &str, code_id: &str, tooth: &str) -> Value {
    json!({
        "command": command,
        "input": {
            "chart_id": chart_id,
            "procedure_code_id": code_id,
            "service_date": SERVICE_DAY,
            "provider_id": PROVIDER,
            "office_id": OFFICE,
            "target": target(tooth, Some("O")),
            "plan_item_id": null,
            "material": null,
            "alloy": null,
        }
    })
}

async fn post_command(
    office: &Office,
    cookie: &str,
    chart_id: &str,
    key: &str,
    command: &Value,
) -> Reply {
    send(
        &office.app,
        post_json(
            &commands_path(chart_id),
            cookie,
            &json!({ "idempotency_key": key, "commands": [command] }),
        ),
    )
    .await
}

async fn post_commands(
    office: &Office,
    cookie: &str,
    chart_id: &str,
    key: &str,
    commands: &[Value],
) -> Reply {
    send(
        &office.app,
        post_json(
            &commands_path(chart_id),
            cookie,
            &json!({ "idempotency_key": key, "commands": commands }),
        ),
    )
    .await
}

#[tokio::test]
async fn recording_tooth_28_as_missing_shows_the_tooth_missing() {
    run_task(1).await;
}

#[tokio::test]
async fn mod_caries_on_tooth_2_is_a_condition_on_three_surfaces() {
    run_task(2).await;
}

#[tokio::test]
async fn existing_mo_amalgam_on_tooth_14_is_on_two_surfaces() {
    run_task(3).await;
}

#[tokio::test]
async fn existing_pfm_crown_on_tooth_19_covers_the_whole_tooth() {
    run_task(4).await;
}

#[tokio::test]
async fn proposed_root_canal_on_tooth_18_shows_in_the_selected_plan() {
    run_task(5).await;
}

#[tokio::test]
async fn proposed_pfm_bridge_shows_retainers_and_a_pontic() {
    run_task(6).await;
}

#[tokio::test]
async fn two_millimetre_pockets_on_teeth_1_to_8_fill_the_perio_exam() {
    run_task(7).await;
}

#[tokio::test]
async fn buccal_bleeding_on_tooth_12_flags_three_sites() {
    run_task(8).await;
}

#[tokio::test]
async fn deleting_the_mo_amalgam_undoes_the_last_entry_and_enters_an_older_one_in_error() {
    run_task(9).await;
}

#[tokio::test]
async fn undo_of_the_returned_command_restores_the_chart() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let recorded = recorded.json();
    assert_eq!(recorded["undoable"], true);
    let painted = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&painted, "28"))["presence"],
        "missing"
    );
    let undone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo",
        &json!({
            "command": "undo",
            "undone_command_id": recorded["command_id"],
            "reason": "Undone from the chart quick line",
        }),
    )
    .await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_eq!(undone.json()["undoable"], false);
    let restored = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(tooth_facts(tooth_named(&restored, "28")), blank_tooth());
}

fn tooth_named<'a>(state: &'a Value, designation: &str) -> &'a Value {
    state["teeth"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tooth| tooth["tooth"] == designation)
        .unwrap()
}

#[tokio::test]
async fn complete_procedure_and_record_completed_procedure_both_complete_the_tooth() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    for (command, tooth, key) in [
        ("complete_procedure", "3", "complete"),
        ("record_completed_procedure", "14", "recorded"),
    ] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &completed(command, &office.chart_id, RESTORATION, tooth),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{command}");
        assert_eq!(reply.json()["undoable"], true, "{command}");
        let state = send(
            &office.app,
            get(&state_path(&office.chart_id, None), &cookie),
        )
        .await
        .json();
        let facts = tooth_facts(tooth_named(&state, tooth));
        assert_eq!(
            facts["surfaces"]["occlusal_incisal"][0]["kind"], "restoration",
            "{command}"
        );
        assert_eq!(
            facts["surfaces"]["occlusal_incisal"][0]["legend"], "completed",
            "{command}"
        );
    }
}

#[tokio::test]
async fn entering_a_procedure_whose_code_is_not_yet_in_force_returns_its_staff_sentence_and_writes_nothing()
 {
    let office = office().await;
    office.store.call(|db| {
        execute!(db, "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')", (RESTORATION, PRACTICE));
        execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2027, '2027-01-01', 'FX4')", [RESTORATION]);
    }).await.unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    for (command, key) in [
        ("complete_procedure", "complete"),
        ("record_completed_procedure", "recorded"),
    ] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &completed(command, &office.chart_id, RESTORATION, "3"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{command}");
        assert_eq!(reply.json()["error"], "code_not_effective", "{command}");
        assert_eq!(
            reply.json()["message"],
            "That code was not valid on the date of service. Choose a code that was.",
            "{command}"
        );
    }
    let mut after = stored_rows(&office.store).await;
    assert_eq!(after["audit_event"], before["audit_event"] + 2);
    after.insert("audit_event", before["audit_event"]);
    assert_eq!(after, before);
}

fn with_override(mut command: Value, reason: &str) -> Value {
    command["input"]["missing_tooth_override"] = json!(reason);
    command
}

async fn override_audits(office: &Office) -> i64 {
    count(
        &office.store,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'override_missing_tooth'",
    )
    .await
}

#[tokio::test]
async fn a_finding_on_a_tooth_shown_missing_is_refused_with_the_tooth_named_until_it_carries_a_reason()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let missing = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(missing.status, StatusCode::OK);
    assert!(missing.json()["warnings"].as_array().unwrap().is_empty());
    let caries = finding(&office.chart_id, "caries", "28", Some("O"));
    let refused = post_command(&office, &cookie, &office.chart_id, "caries", &caries).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    let body = refused.json();
    assert_eq!(body["error"], "tooth_shown_missing");
    assert_eq!(
        body["message"],
        "Tooth 28 is shown missing; add a reason to chart on it anyway."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        1
    );
    assert_eq!(override_audits(&office).await, 0);
    let overridden = with_override(caries, "patient insists on a filling");
    let retry = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "caries-override",
        &overridden,
    )
    .await;
    assert_eq!(retry.status, StatusCode::OK);
    assert!(retry.json()["warnings"].as_array().unwrap().is_empty());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        2
    );
    assert_eq!(override_audits(&office).await, 1);
    let replay = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "caries-override",
        &overridden,
    )
    .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), retry.json());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        2
    );
    assert_eq!(override_audits(&office).await, 1);
}

#[tokio::test]
async fn a_blank_missing_tooth_override_is_refused_as_a_reason_required() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    let blank = with_override(finding(&office.chart_id, "caries", "28", Some("O")), "  ");
    let refused = post_command(&office, &cookie, &office.chart_id, "blank", &blank).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "reason_required");
    assert_eq!(refused.json()["message"], "Enter a reason for this change.");
}

#[tokio::test]
async fn a_plan_item_with_the_wrong_surface_count_returns_the_warning() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FXS', 'surface', 2, 'restoration')",
                (TWO_SURFACE, PRACTICE),
            );
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "plan",
        &json!({
            "command": "plan_items",
            "items": [{
                "procedure_code_id": TWO_SURFACE,
                "phase": 1,
                "target": target("3", Some("O")),
                "material": null,
                "alloy": null,
            }]
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["undoable"], true);
    assert_eq!(
        body["warnings"],
        json!([{
            "kind": "code_anatomy",
            "item_index": 0,
            "warning": { "kind": "surface_count_mismatch", "expected": 2, "actual": 1 }
        }])
    );
}

#[tokio::test]
async fn two_plan_item_posts_create_one_plan() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let first = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "root",
        &plan_item("fx-root-canal"),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.json()["undoable"], true);
    let second = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "retainer",
        &plan_item("fx-bridge-retainer"),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.json()["undoable"], true);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM treatment_plan").await,
        1
    );
    assert_eq!(
        current_plan_codes(&office.store).await,
        ["fx-root-canal", "fx-bridge-retainer"]
    );
}

#[tokio::test]
async fn undo_of_the_second_plan_entry_leaves_the_first_item() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let first = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "root",
        &plan_item("fx-root-canal"),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let second = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "retainer",
        &plan_item("fx-bridge-retainer"),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);
    let undone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo-retainer",
        &json!({
            "command": "undo",
            "undone_command_id": second.json()["command_id"],
            "reason": "Undone from the chart quick line",
        }),
    )
    .await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM treatment_plan").await,
        1
    );
    assert_eq!(current_plan_codes(&office.store).await, ["fx-root-canal"]);
}

#[tokio::test]
async fn replaying_an_idempotency_key_returns_the_stored_result_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "caries", "3", Some("O"));
    let first = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    assert_eq!(first.status, StatusCode::OK);
    let findings = count(&office.store, "SELECT COUNT(*) FROM finding").await;
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let replay = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), first.json());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        findings
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

#[tokio::test]
async fn replaying_an_idempotency_key_with_a_different_body_conflicts() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let first = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "once",
        &finding(&office.chart_id, "caries", "3", Some("O")),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let findings = count(&office.store, "SELECT COUNT(*) FROM finding").await;
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let replay = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "once",
        &finding(&office.chart_id, "caries", "4", Some("O")),
    )
    .await;
    assert_eq!(replay.status, StatusCode::CONFLICT);
    assert_eq!(replay.json()["error"], "idempotency_key_reused");
    assert_eq!(
        replay.json()["message"],
        "That entry was already submitted with different details. Try again."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        findings
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

fn bad_provider_procedure(chart_id: &str, code_id: &str) -> Value {
    json!({
        "command": "complete_procedure",
        "input": {
            "chart_id": chart_id,
            "procedure_code_id": code_id,
            "service_date": SERVICE_DAY,
            "provider_id": "not-a-provider",
            "office_id": OFFICE,
            "target": target("3", Some("O")),
            "plan_item_id": null,
            "material": null,
            "alloy": null,
        }
    })
}

#[tokio::test]
async fn a_refused_later_command_rolls_the_whole_entry_back() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let reply = post_commands(
        &office,
        &cookie,
        &office.chart_id,
        "entry",
        &[
            finding(&office.chart_id, "missing", "28", None),
            bad_provider_procedure(&office.chart_id, RESTORATION),
        ],
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "unknown_reference");
    assert_eq!(
        reply.json()["message"],
        "A selected record could not be found. Select it again and retry."
    );
    let mut expected = before;
    *expected.get_mut("audit_event").unwrap() += 1;
    assert_eq!(stored_rows(&office.store).await, expected);
    assert_eq!(
        audits(&office.store, CLINICIAN, "complete_procedure").await,
        vec![(
            "failed".into(),
            None,
            "command".into(),
            Some(office.patient_id.clone())
        )]
    );
    assert_eq!(
        audits(&office.store, CLINICIAN, "record_finding").await,
        Vec::new()
    );
}

#[tokio::test]
async fn missing_tooth_batch_refusal_rolls_back_and_the_same_key_retries() {
    let office = office().await;
    office.store.call(|db| {
        execute!(db, "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')", (RESTORATION, PRACTICE));
        execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
    }).await.unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let commands = [
        finding(&office.chart_id, "missing", "16", None),
        completed("complete_procedure", &office.chart_id, RESTORATION, "16"),
    ];
    for attempt in 1..=2 {
        let reply = post_commands(
            &office,
            &cookie,
            &office.chart_id,
            "missing-entry",
            &commands,
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(reply.json()["error"], "tooth_shown_missing");
        assert_eq!(
            reply.json()["message"],
            "Tooth 16 is shown missing; add a reason to chart on it anyway."
        );
        let mut expected = before.clone();
        *expected.get_mut("audit_event").unwrap() += attempt;
        assert_eq!(stored_rows(&office.store).await, expected);
        assert_eq!(
            audits(&office.store, CLINICIAN, "complete_procedure").await,
            vec![
                (
                    "failed".into(),
                    None,
                    "command".into(),
                    Some(office.patient_id.clone())
                );
                attempt as usize
            ]
        );
        assert_eq!(
            audits(&office.store, CLINICIAN, "record_finding").await,
            Vec::new()
        );
    }
    let state = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&state, "16"))["presence"],
        "erupted"
    );
}

#[tokio::test]
async fn replaying_a_batch_key_returns_the_stored_result_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let commands = [
        finding(&office.chart_id, "missing", "28", None),
        finding(&office.chart_id, "missing", "27", None),
    ];
    let first = post_commands(&office, &cookie, &office.chart_id, "entry", &commands).await;
    assert_eq!(first.status, StatusCode::OK);
    let body = first.json();
    assert_eq!(body["undoable"], true);
    assert_eq!(body["command_ids"].as_array().unwrap().len(), 2);
    assert_eq!(body["command_id"], body["command_ids"][0]);
    let stored = stored_rows(&office.store).await;
    let replay = post_commands(&office, &cookie, &office.chart_id, "entry", &commands).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), body);
    assert_eq!(stored_rows(&office.store).await, stored);
    let shorter = post_commands(&office, &cookie, &office.chart_id, "entry", &commands[..1]).await;
    assert_eq!(shorter.status, StatusCode::CONFLICT);
    assert_eq!(shorter.json()["error"], "idempotency_key_reused");
    assert_eq!(
        shorter.json()["message"],
        "That entry was already submitted with different details. Try again."
    );
    let mut after_conflict = stored.clone();
    *after_conflict.get_mut("audit_event").unwrap() += 1;
    assert_eq!(stored_rows(&office.store).await, after_conflict);
    let failed: Vec<_> = audits(&office.store, CLINICIAN, "record_finding")
        .await
        .into_iter()
        .filter(|row| row.0 == "failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].2, "command");
}

#[tokio::test]
async fn undo_of_a_batch_retracts_every_command() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_commands(
        &office,
        &cookie,
        &office.chart_id,
        "entry",
        &[
            finding(&office.chart_id, "missing", "28", None),
            finding(&office.chart_id, "missing", "27", None),
        ],
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let recorded = recorded.json();
    let painted = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&painted, "28"))["presence"],
        "missing"
    );
    assert_eq!(
        tooth_facts(tooth_named(&painted, "27"))["presence"],
        "missing"
    );
    let ids = recorded["command_ids"].as_array().unwrap();
    let undos: Vec<Value> = ids
        .iter()
        .rev()
        .map(|id| {
            json!({
                "command": "undo",
                "undone_command_id": id,
                "reason": "Undone from the chart quick line",
            })
        })
        .collect();
    let undone = post_commands(&office, &cookie, &office.chart_id, "undo-entry", &undos).await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_eq!(undone.json()["undoable"], false);
    assert_eq!(undone.json()["command_ids"].as_array().unwrap().len(), 2);
    let restored = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(tooth_facts(tooth_named(&restored, "28")), blank_tooth());
    assert_eq!(tooth_facts(tooth_named(&restored, "27")), blank_tooth());
}

#[tokio::test]
async fn the_same_idempotency_key_on_another_chart_conflicts() {
    let office = office().await;
    let other = office
        .store
        .call(|db| open_chart(db, "other-person", "Grace").0)
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let command = json!({
        "command": "plan_items",
        "items": [{
            "procedure_code_id": "fx-root-canal",
            "phase": 1,
            "target": target("18", None),
            "material": null,
            "alloy": null,
        }]
    });
    let first = post_command(&office, &cookie, &office.chart_id, "plan", &command).await;
    assert_eq!(first.status, StatusCode::OK);
    let plans = count(&office.store, "SELECT COUNT(*) FROM treatment_plan").await;
    let replay = post_command(&office, &cookie, &other, "plan", &command).await;
    assert_eq!(replay.status, StatusCode::CONFLICT);
    assert_eq!(replay.json()["error"], "idempotency_key_reused");
    assert_eq!(
        replay.json()["message"],
        "That entry was already submitted with different details. Try again."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM treatment_plan").await,
        plans
    );
}

#[tokio::test]
async fn an_empty_idempotency_key_is_a_bad_request() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "empty_idempotency_key");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

#[tokio::test]
async fn a_chart_command_body_that_sends_only_command_is_rejected() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let reply = send(
        &office.app,
        post_json(
            &commands_path(&office.chart_id),
            &cookie,
            &json!({
                "idempotency_key": "once",
                "command": finding(&office.chart_id, "missing", "28", None),
            }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "malformed_body");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

#[tokio::test]
async fn a_chart_command_body_that_sends_both_command_and_commands_is_rejected() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "missing", "28", None);
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let reply = send(
        &office.app,
        post_json(
            &commands_path(&office.chart_id),
            &cookie,
            &json!({
                "idempotency_key": "once",
                "command": command,
                "commands": [command],
            }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "malformed_body");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

#[tokio::test]
async fn a_malformed_command_body_is_a_bad_request() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let reply = send(
        &office.app,
        post_json(
            &commands_path(&office.chart_id),
            &cookie,
            &json!({ "idempotency_key": "once" }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "malformed_body");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
}

#[tokio::test]
async fn a_command_that_takes_no_fields_refuses_a_stray_field_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let strays = [
        ("tooth", json!("14")),
        ("patient_id", json!("another-patient")),
        ("appointment_id", json!("some-visit")),
        ("chart_id", json!(office.chart_id)),
        ("premed_taken", json!(true)),
    ];
    for command in ["premed_taken", "no_known_allergies"] {
        for (name, value) in &strays {
            let before = stored_rows(&office.store).await;
            let mut body = json!({ "command": command });
            body[name] = value.clone();
            let reply = post_command(&office, &cookie, &office.chart_id, "stray", &body).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{command} {name}");
            assert_eq!(reply.json()["error"], "malformed_body", "{command} {name}");
            assert_eq!(stored_rows(&office.store).await, before, "{command} {name}");
        }
    }
}

#[tokio::test]
async fn a_stray_field_inside_a_perio_entrys_teeth_range_is_refused_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let entries = json!([{
        "teeth": { "first": 3, "last": 3, "tooth": "14" },
        "sites": ["DB"],
        "depth_mm": 4,
        "bleeding": true,
    }]);
    let exam = json!({ "chart_id": office.chart_id, "exam_on": "2026-11-04", "entries": entries });
    let commands = [
        json!({ "command": "record_perio_exam", "input": exam }),
        json!({ "command": "record_perio_readings", "input": exam }),
        json!({ "command": "add_perio_readings", "exam_id": "exam", "entries": entries }),
        json!({ "command": "revise_perio_exam", "exam_id": "exam", "entries": entries, "reason": "typo" }),
    ];
    for command in commands {
        let before = stored_rows(&office.store).await;
        let reply = post_command(&office, &cookie, &office.chart_id, "stray-teeth", &command).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{command}");
        assert_eq!(reply.json()["error"], "malformed_body", "{command}");
        assert_eq!(stored_rows(&office.store).await, before, "{command}");
    }
}

#[tokio::test]
async fn recording_without_chart_record_is_forbidden_and_audited_denied() {
    let office = office().await;
    let cookie = cookie(&office.app, FRONT_DESK).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        0
    );
    let denied = audits(&office.store, FRONT_DESK, "record_finding").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("chart.record"));
    assert_eq!(denied[0].2, "command");
    assert_eq!(denied[0].3.as_deref(), Some(office.patient_id.as_str()));
}

#[tokio::test]
async fn a_hygienist_can_undo_their_own_chart_entry_the_same_day() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, HYGIENIST).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let recorded = recorded.json();
    assert_eq!(recorded["undoable"], true);
    let painted = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&painted, "28"))["presence"],
        "missing"
    );
    let undone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo",
        &json!({
            "command": "undo",
            "undone_command_id": recorded["command_id"],
            "reason": "Undone from the chart quick line",
        }),
    )
    .await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_eq!(undone.json()["undoable"], false);
    let restored = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(tooth_facts(tooth_named(&restored, "28")), blank_tooth());
}

#[tokio::test]
async fn undo_of_another_users_entry_is_forbidden() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
    let clinician = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &clinician,
        &office.chart_id,
        "caries",
        &finding(&office.chart_id, "caries", "3", Some("O")),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let command_id = recorded.json()["command_id"].clone();
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let reply = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "undo",
        &json!({
            "command": "undo",
            "undone_command_id": command_id,
            "reason": "Undone from the chart quick line",
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    let denied = audits(&office.store, HYGIENIST, "undo").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("chart.correct_any"));
    let state = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &clinician),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&state, "3"))["surfaces"]["occlusal_incisal"][0]["kind"],
        "caries"
    );
}

#[tokio::test]
async fn enter_in_error_after_posted_money_conflicts() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO account (id, practice_id, role, name) \
                 VALUES (?1, ?2, 'accounts_receivable', 'Accounts receivable')",
                (CHARGE_RECEIVABLE, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO account (id, practice_id, role, name) \
                 VALUES (?1, ?2, 'production', 'Production')",
                (CHARGE_PRODUCTION, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
                (CHARGE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
                (CHARGE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                 VALUES (?1, ?2, '2020-01-01', 10000)",
                (CHARGE_SCHEDULE, RESTORATION),
            );
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let completed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "done",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let procedure_id = command_result(
        &office.store,
        completed.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let patient_id = office.patient_id.clone();
    let charged_procedure = procedure_id.clone();
    office
        .store
        .call(move |db| {
            let person_id: String = db
                .conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE id = ?1",
                    [&patient_id],
                    |row| row.get(0),
                )
                .unwrap();
            patients::set_responsible_party(
                db,
                &CommandRequest {
                    user_id: FRONT_DESK,
                    idempotency_key: "responsible",
                    request_hash: "responsible",
                },
                &NewResponsibleParty {
                    patient_id: &patient_id,
                    person_id: &person_id,
                    effective_from: NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
                },
            )
            .unwrap();
            charges::post_charge(
                db,
                &CommandRequest {
                    user_id: FRONT_DESK,
                    idempotency_key: "charge",
                    request_hash: "charge",
                },
                &charged_procedure,
            )
            .unwrap();
        })
        .await
        .unwrap();
    assert_eq!(
        text(
            &office.store,
            "SELECT command.operation FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
             WHERE line.procedure_id = ?1 LIMIT 1",
            &procedure_id,
        )
        .await,
        "post_charge"
    );
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "error",
        &json!({
            "command": "enter_in_error",
            "stream": { "procedure": procedure_id },
            "reason": "charged the wrong tooth",
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "procedure_has_posted_money");
    assert_eq!(
        reply.json()["message"],
        "That procedure has posted charges or payments. Resolve them before changing it."
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT status FROM procedure WHERE id = ?1",
            &procedure_id
        )
        .await,
        "completed"
    );
}

const SECOND_RESTORATION: &str = "fx-second-restoration";
const MONEY_FIELD_SENTENCE: &str = "That procedure has posted charges or payments, so only its tooth, surfaces, material or alloy can be corrected. Reverse the charge on the ledger to change its code, date, provider or office.";

#[tokio::test]
async fn revising_the_code_of_a_charged_procedure_conflicts_and_writes_nothing() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX5', 'surface', 1, 'restoration')",
                (SECOND_RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX5')", [SECOND_RESTORATION]);
        })
        .await
        .unwrap();
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO account (id, practice_id, role, name) \
                 VALUES (?1, ?2, 'accounts_receivable', 'Accounts receivable')",
                (CHARGE_RECEIVABLE, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO account (id, practice_id, role, name) \
                 VALUES (?1, ?2, 'production', 'Production')",
                (CHARGE_PRODUCTION, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
                (CHARGE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
                (CHARGE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                 VALUES (?1, ?2, '2020-01-01', 10000)",
                (CHARGE_SCHEDULE, RESTORATION),
            );
            execute!(
                db,
                "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                 VALUES (?1, ?2, '2020-01-01', 44000)",
                (CHARGE_SCHEDULE, SECOND_RESTORATION),
            );
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let completed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "done",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let procedure_id = command_result(
        &office.store,
        completed.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let patient_id = office.patient_id.clone();
    let charged_procedure = procedure_id.clone();
    office
        .store
        .call(move |db| {
            let person_id: String = db
                .conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE id = ?1",
                    [&patient_id],
                    |row| row.get(0),
                )
                .unwrap();
            patients::set_responsible_party(
                db,
                &CommandRequest {
                    user_id: FRONT_DESK,
                    idempotency_key: "responsible",
                    request_hash: "responsible",
                },
                &NewResponsibleParty {
                    patient_id: &patient_id,
                    person_id: &person_id,
                    effective_from: NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
                },
            )
            .unwrap();
            charges::post_charge(
                db,
                &CommandRequest {
                    user_id: FRONT_DESK,
                    idempotency_key: "charge",
                    request_hash: "charge",
                },
                &charged_procedure,
            )
            .unwrap();
        })
        .await
        .unwrap();
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let entries = count(&office.store, "SELECT COUNT(*) FROM journal_entry").await;
    let lines = count(&office.store, "SELECT COUNT(*) FROM journal_line").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise",
        &json!({
            "command": "revise_procedure",
            "procedure_id": procedure_id,
            "code": "FX5",
            "target": target("3", Some("O")),
            "reason": "wrong code",
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "procedure_money_field_changed");
    assert_eq!(reply.json()["message"], MONEY_FIELD_SENTENCE);
    assert_eq!(
        text(
            &office.store,
            "SELECT procedurecode.code FROM procedure \
             JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
             WHERE procedure.id = ?1",
            &procedure_id,
        )
        .await,
        "FX4"
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(fee_cents AS TEXT) FROM procedure WHERE id = ?1",
            &procedure_id,
        )
        .await,
        "10000"
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM journal_entry").await,
        entries
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM journal_line").await,
        lines
    );
}

#[tokio::test]
async fn an_unknown_chart_is_not_found() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        UNKNOWN_CHART,
        "missing",
        &finding(UNKNOWN_CHART, "missing", "28", None),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        0
    );
}

#[tokio::test]
async fn a_command_whose_chart_is_not_the_route_conflicts() {
    let office = office().await;
    let other = office
        .store
        .call(|db| open_chart(db, "other-person", "Grace").0)
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let mismatched = post_command(
        &office,
        &cookie,
        &other,
        "missing",
        &finding(&office.chart_id, "missing", "28", None),
    )
    .await;
    assert_eq!(mismatched.status, StatusCode::CONFLICT);
    assert_eq!(mismatched.json()["error"], "chart_mismatch");
    assert_eq!(
        mismatched.json()["message"],
        "This entry belongs to another chart. Open that chart to change it."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM finding").await,
        0
    );
    assert!(
        audits(&office.store, CLINICIAN, "record_finding")
            .await
            .is_empty()
    );

    let exam = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "exam",
        &json!({
            "command": "record_perio_exam",
            "input": {
                "chart_id": office.chart_id,
                "exam_on": SERVICE_DAY,
                "entries": [{
                    "teeth": { "first": 12, "last": 12 },
                    "sites": ["B"],
                    "depth_mm": 2,
                    "bleeding": null,
                }]
            }
        }),
    )
    .await;
    assert_eq!(exam.status, StatusCode::OK);
    let exam_id = command_result(&office.store, exam.json()["command_id"].as_str().unwrap()).await;
    let sites = count(&office.store, "SELECT COUNT(*) FROM perio_site").await;
    let other_exam = post_command(
        &office,
        &cookie,
        &other,
        "readings",
        &json!({
            "command": "add_perio_readings",
            "exam_id": exam_id,
            "entries": [{
                "teeth": { "first": 12, "last": 12 },
                "sites": ["L"],
                "depth_mm": 3,
                "bleeding": null,
            }]
        }),
    )
    .await;
    assert_eq!(other_exam.status, StatusCode::CONFLICT);
    assert_eq!(other_exam.json()["error"], "chart_mismatch");
    assert_eq!(
        other_exam.json()["message"],
        "This entry belongs to another chart. Open that chart to change it."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        sites
    );

    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "caries",
        &finding(&office.chart_id, "caries", "3", Some("O")),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let other_undo = post_command(
        &office,
        &cookie,
        &other,
        "undo",
        &json!({
            "command": "undo",
            "undone_command_id": recorded.json()["command_id"],
            "reason": "Undone from the chart quick line",
        }),
    )
    .await;
    assert_eq!(other_undo.status, StatusCode::CONFLICT);
    assert_eq!(other_undo.json()["error"], "chart_mismatch");
    assert_eq!(
        other_undo.json()["message"],
        "This entry belongs to another chart. Open that chart to change it."
    );
    let state = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&state, "3"))["surfaces"]["occlusal_incisal"][0]["kind"],
        "caries"
    );
}

fn perio_exam_with_extras(office: &Office, recession_mm: i64) -> Value {
    json!({
        "command": "record_perio_exam",
        "input": {
            "chart_id": office.chart_id,
            "exam_on": SERVICE_DAY,
            "entries": [{
                "teeth": { "first": 12, "last": 12 },
                "sites": ["B"],
                "depth_mm": 4,
                "bleeding": null,
                "suppuration": true,
                "recession_mm": recession_mm,
            }]
        }
    })
}

#[tokio::test]
async fn suppuration_and_recession_posted_as_a_command_come_back_with_the_derived_attachment_level()
{
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "extras",
        &perio_exam_with_extras(&office, -1),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let exam = send(&office.app, get(&perio_path(&office.chart_id), &cookie))
        .await
        .json();
    let reading = &exam["sites"][0];
    assert_eq!(reading["suppuration"], true);
    assert_eq!(reading["recession_mm"], -1);
    assert_eq!(reading["cal_mm"], 3);
}

#[tokio::test]
async fn a_recession_beyond_fifteen_millimetres_conflicts_as_recession_out_of_range() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "too-far",
        &perio_exam_with_extras(&office, 16),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "recession_out_of_range");
    assert_eq!(
        refused.json()["message"],
        "Enter recession from -15 to 15 mm."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        0
    );
}

#[tokio::test]
async fn a_recession_of_two_hundred_conflicts_as_recession_out_of_range() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "too-far",
        &perio_exam_with_extras(&office, 200),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "recession_out_of_range");
    assert_eq!(
        refused.json()["message"],
        "Enter recession from -15 to 15 mm."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        0
    );
}

#[tokio::test]
async fn a_recession_of_negative_two_hundred_conflicts_as_recession_out_of_range() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "too-far",
        &perio_exam_with_extras(&office, -200),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "recession_out_of_range");
    assert_eq!(
        refused.json()["message"],
        "Enter recession from -15 to 15 mm."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        0
    );
}

#[tokio::test]
async fn a_recession_of_one_thousand_conflicts_as_recession_out_of_range() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "too-far",
        &perio_exam_with_extras(&office, 1000),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "recession_out_of_range");
    assert_eq!(
        refused.json()["message"],
        "Enter recession from -15 to 15 mm."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        0
    );
}

#[tokio::test]
async fn a_recession_of_two_hundred_fifty_six_conflicts_as_recession_out_of_range() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "too-far",
        &perio_exam_with_extras(&office, 256),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "recession_out_of_range");
    assert_eq!(
        refused.json()["message"],
        "Enter recession from -15 to 15 mm."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        0
    );
}

fn perio_reading(site: &str, depth_mm: u8) -> Value {
    json!({
        "teeth": { "first": 12, "last": 12 },
        "sites": [site],
        "depth_mm": depth_mm,
        "bleeding": null,
    })
}

#[tokio::test]
async fn enter_in_error_of_another_charts_procedure_conflicts() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let completed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "done",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let procedure_id = command_result(
        &office.store,
        completed.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "error",
        &json!({
            "command": "enter_in_error",
            "stream": { "procedure": procedure_id },
            "reason": "wrong chart",
        }),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
    assert_eq!(
        text(
            &office.store,
            "SELECT status FROM procedure WHERE id = ?1",
            &procedure_id
        )
        .await,
        "completed"
    );
}

#[tokio::test]
async fn enter_in_error_of_another_charts_finding_conflicts() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "caries",
        &finding(&office.chart_id, "caries", "3", Some("O")),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let finding_id = command_result(
        &office.store,
        recorded.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "error",
        &json!({
            "command": "enter_in_error",
            "stream": { "finding": finding_id },
            "reason": "wrong chart",
        }),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
    assert_eq!(
        text(
            &office.store,
            "SELECT status FROM finding WHERE id = ?1",
            &finding_id
        )
        .await,
        "recorded"
    );
    let state = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(
        tooth_facts(tooth_named(&state, "3"))["surfaces"]["occlusal_incisal"][0]["kind"],
        "caries"
    );
}

#[tokio::test]
async fn enter_in_error_of_another_charts_perio_exam_conflicts() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "exam",
        &json!({
            "command": "record_perio_exam",
            "input": {
                "chart_id": office.chart_id,
                "exam_on": SERVICE_DAY,
                "entries": [perio_reading("B", 2)],
            }
        }),
    )
    .await;
    assert_eq!(exam.status, StatusCode::OK);
    let exam_id = command_result(&office.store, exam.json()["command_id"].as_str().unwrap()).await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "error",
        &json!({
            "command": "enter_in_error",
            "stream": { "perio_exam": exam_id },
            "reason": "wrong chart",
        }),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
    assert_eq!(
        text(
            &office.store,
            "SELECT status FROM perio_exam WHERE id = ?1",
            &exam_id
        )
        .await,
        "recorded"
    );
}

#[tokio::test]
async fn completed_procedure_payload_for_another_chart_conflicts() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    for command in ["complete_procedure", "record_completed_procedure"] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            command,
            &completed(command, &other, RESTORATION, "3"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{command}");
        assert_eq!(reply.json()["error"], "chart_mismatch", "{command}");
        assert_eq!(stored_rows(&office.store).await, before, "{command}");
    }
}

#[tokio::test]
async fn add_perio_readings_for_an_exam_on_another_chart_conflicts() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "exam",
        &json!({
            "command": "record_perio_exam",
            "input": {
                "chart_id": office.chart_id,
                "exam_on": SERVICE_DAY,
                "entries": [perio_reading("B", 2)],
            }
        }),
    )
    .await;
    assert_eq!(exam.status, StatusCode::OK);
    let exam_id = command_result(&office.store, exam.json()["command_id"].as_str().unwrap()).await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "readings",
        &json!({
            "command": "add_perio_readings",
            "exam_id": exam_id,
            "entries": [perio_reading("L", 3)],
        }),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
}

#[tokio::test]
async fn record_perio_exam_for_another_chart_conflicts() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "exam",
        &json!({
            "command": "record_perio_exam",
            "input": {
                "chart_id": other,
                "exam_on": SERVICE_DAY,
                "entries": [perio_reading("B", 2)],
            }
        }),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
}

fn perio_readings_command(chart_id: &str, exam_on: &str, site: &str) -> Value {
    json!({
        "command": "record_perio_readings",
        "input": {
            "chart_id": chart_id,
            "exam_on": exam_on,
            "entries": [perio_reading(site, 2)],
        }
    })
}

#[tokio::test]
async fn record_perio_readings_adds_to_the_exam_of_the_date_and_starts_one_for_a_new_date() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let first = post_command(
        &office,
        &cookie,
        &chart,
        "first",
        &perio_readings_command(&chart, SERVICE_DAY, "B"),
    )
    .await;
    let same_day = post_command(
        &office,
        &cookie,
        &chart,
        "same-day",
        &perio_readings_command(&chart, SERVICE_DAY, "L"),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(same_day.status, StatusCode::OK);
    assert_eq!(first.json()["undoable"], true);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_exam").await,
        1
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_site").await,
        2
    );

    let later = post_command(
        &office,
        &cookie,
        &chart,
        "later",
        &perio_readings_command(&chart, "2026-11-10", "B"),
    )
    .await;
    assert_eq!(later.status, StatusCode::OK);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_exam").await,
        2
    );
    assert_eq!(
        audits(&office.store, CLINICIAN, "record_perio_readings")
            .await
            .len(),
        3
    );
}

#[tokio::test]
async fn record_perio_readings_for_another_chart_conflicts() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "readings",
        &perio_readings_command(&other, SERVICE_DAY, "B"),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
}

fn show_primary(show: bool) -> Value {
    json!({ "command": "set_show_primary_teeth", "show": show })
}

#[tokio::test]
async fn posting_set_show_primary_teeth_returns_the_command_id() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(before.json()["show_primary_teeth"], false);
    assert_eq!(before.json()["birth_date"], Value::Null);
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "show",
        &show_primary(true),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert!(!body["command_id"].as_str().unwrap().is_empty());
    assert_eq!(body["undoable"], true);
    assert!(body["warnings"].as_array().unwrap().is_empty());
    let after = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(after["show_primary_teeth"], true);
}

#[tokio::test]
async fn a_user_without_chart_record_cannot_set_show_primary_teeth() {
    let office = office().await;
    let cookie = cookie(&office.app, FRONT_DESK).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "show",
        &show_primary(true),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    let flag: i64 = office
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT show_primary_teeth FROM chart", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(flag, 0);
    let denied = audits(&office.store, FRONT_DESK, "set_show_primary_teeth").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("chart.record"));
}

#[tokio::test]
async fn replaying_set_show_primary_teeth_returns_the_stored_command() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let command = show_primary(true);
    let first = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    assert_eq!(first.status, StatusCode::OK);
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let replay = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), first.json());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
    let changed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "once",
        &show_primary(false),
    )
    .await;
    assert_eq!(changed.status, StatusCode::CONFLICT);
    assert_eq!(changed.json()["error"], "idempotency_key_reused");
    assert_eq!(
        changed.json()["message"],
        "That entry was already submitted with different details. Try again."
    );
    let after = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(after["show_primary_teeth"], true);
}

#[tokio::test]
async fn undoing_set_show_primary_teeth_restores_the_hidden_chart() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let shown = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "show",
        &show_primary(true),
    )
    .await;
    assert_eq!(shown.status, StatusCode::OK);
    let command_id = shown.json()["command_id"].as_str().unwrap().to_string();
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo",
        &json!({
            "command": "undo_show_primary_teeth",
            "undone_command_id": command_id,
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["undoable"], false);
    let after = send(
        &office.app,
        get(&state_path(&office.chart_id, None), &cookie),
    )
    .await
    .json();
    assert_eq!(after["show_primary_teeth"], false);
}

fn today_visit_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/today-visit")
}

fn weekday_from_sunday(day: &str) -> i64 {
    i64::from(
        NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .weekday()
            .num_days_from_sunday(),
    )
}

fn cover_provider(db: &Db, office_id: &str) {
    execute!(
        db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) \
         VALUES (?1, ?2, '2020-01-01')",
        (PROVIDER, office_id),
    );
    execute!(
        db,
        "INSERT INTO availability_rule \
         (office_id, provider_id, weekday, start_time, end_time, effective_from) \
         VALUES (?1, ?2, ?3, '08:00', '17:00', '2020-01-01')",
        (office_id, PROVIDER, weekday_from_sunday(SERVICE_DAY)),
    );
}

fn book_today(db: &Db, office_id: &str, patient_id: &str, key: &str) -> String {
    cover_provider(db, office_id);
    book_between(db, office_id, patient_id, key, ("09:00:00", "10:00:00"))
}

fn book_between(
    db: &Db,
    office_id: &str,
    patient_id: &str,
    key: &str,
    (from, to): (&str, &str),
) -> String {
    let starts = format!("{SERVICE_DAY}T{from}");
    let ends = format!("{SERVICE_DAY}T{to}");
    let visit = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        db,
        &CommandRequest {
            user_id: CLINICIAN,
            idempotency_key: key,
            request_hash: key,
        },
        &NewAppointment {
            patient_id,
            office_id,
            visit,
            operatory: None,
            dentist: Some(ResourceSegment {
                resource_id: PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn open_other_office(db: &Db) {
    execute!(
        db,
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '9 Other Street', 'Denver', 'CO', '80202', 'America/Denver')",
        [OTHER_BUILDING],
    );
    execute!(
        db,
        "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Other')",
        (OTHER_OFFICE, PRACTICE, OTHER_BUILDING),
    );
}

fn grant(
    db: &Db,
    user_id: &str,
    name: &str,
    role_id: &str,
    permission: &str,
    office_id: Option<&str>,
) {
    execute!(
        db,
        "INSERT INTO user (id, name) VALUES (?1, ?2)",
        (user_id, name),
    );
    execute!(
        db,
        "INSERT INTO role (id, name) VALUES (?1, ?2)",
        (role_id, name),
    );
    execute!(
        db,
        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
        (role_id, permission),
    );
    execute!(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA' || hex(randomblob(11)), ?1, ?2, ?3, '2020-01-01')",
        (user_id, role_id, office_id),
    );
}

async fn book_on(office: &Office, office_id: &str, key: &str) -> String {
    let office_id = office_id.to_string();
    let patient_id = office.patient_id.clone();
    let key = key.to_string();
    office
        .store
        .call(move |db| book_today(db, &office_id, &patient_id, &key))
        .await
        .unwrap()
}

#[tokio::test]
async fn todays_visit_returns_the_office_and_dentist_scheduled_today() {
    let office = office().await;
    let appointment_id = book_on(&office, OFFICE, "today").await;
    let session = cookie(&office.app, CLINICIAN).await;
    let reply = send(
        &office.app,
        get(&today_visit_path(&office.chart_id), &session),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["appointment_id"], appointment_id);
    assert_eq!(body["office_id"], OFFICE);
    assert_eq!(body["chart_id"], office.chart_id);
    let segments = body["provider_segments"].as_array().unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0]["role"], "dentist");
    assert_eq!(segments[0]["provider_id"], PROVIDER);
    assert_eq!(segments[0]["provider_name"], "Dr. Grace");
    assert_eq!(
        segments[0]["starts_local"],
        format!("{SERVICE_DAY}T09:00:00")
    );
    assert_eq!(segments[0]["ends_local"], format!("{SERVICE_DAY}T10:00:00"));
}

async fn add_restoration_code(office: &Office) {
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
}

fn completed_during(visit_id: &str, chart_id: &str) -> Value {
    let mut command = completed("complete_procedure", chart_id, RESTORATION, "3");
    command["input"]["appointment_id"] = json!(visit_id);
    command
}

#[tokio::test]
async fn a_completion_command_carrying_a_visit_id_links_the_procedure_to_that_visit() {
    let office = office().await;
    add_restoration_code(&office).await;
    let visit_id = book_on(&office, OFFICE, "today").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "complete",
        &completed_during(&visit_id, &office.chart_id),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let linked = office
        .store
        .call(|db| {
            db.conn()
                .prepare("SELECT appointment_id, procedure_id FROM appointment_item")
                .unwrap()
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
        })
        .await
        .unwrap();
    let procedure_id = office
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM procedure", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(linked, vec![(visit_id.clone(), procedure_id)]);
    let day_book = send(
        &office.app,
        get(&day_book_path(OFFICE, SERVICE_DAY), &cookie),
    )
    .await
    .json();
    assert_eq!(
        day_book["appointments"][0]["procedure_codes"],
        json!(["FX4"])
    );
}

#[tokio::test]
async fn a_completion_command_without_a_visit_id_writes_no_link_even_with_a_visit_today() {
    let office = office().await;
    add_restoration_code(&office).await;
    book_on(&office, OFFICE, "today").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "complete",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM procedure").await,
        1
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM appointment_item").await,
        0
    );
}

#[tokio::test]
async fn a_completion_command_naming_an_unknown_visit_or_another_charts_visit_is_not_found_and_writes_nothing()
 {
    let office = office().await;
    add_restoration_code(&office).await;
    let (_, other_patient) = office
        .store
        .call(|db| open_chart(db, "other-person", "Grace"))
        .await
        .unwrap();
    let other_visit = office
        .store
        .call(move |db| book_today(db, OFFICE, &other_patient, "other-visit"))
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    for (key, visit_id) in [("unknown", "missing"), ("foreign", other_visit.as_str())] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &completed_during(visit_id, &office.chart_id),
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{key}");
        assert_eq!(reply.json()["error"], "not_found", "{key}");
    }
    let mut after = stored_rows(&office.store).await;
    assert_eq!(after["audit_event"], before["audit_event"] + 2);
    after.insert("audit_event", before["audit_event"]);
    assert_eq!(after, before);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM appointment_item").await,
        0
    );
}

#[test]
fn the_exported_completion_payload_type_carries_an_optional_appointment_id() {
    assert!(api::types_ts::render().contains(
        "export type CompletedProcedurePayload = { chart_id: string, procedure_code_id: string, service_date: string, provider_id: string, office_id: string, target: AnatomicalTargetPayload, plan_item_id: string | null, material: Material | null, alloy: AlloyGrade | null, missing_tooth_override?: string, appointment_id?: string, };"
    ));
}

#[test]
fn the_exported_comparison_types_carry_every_payload_field() {
    let rendered = api::types_ts::render();
    for declaration in [
        "export type PerioDepthStatePayload = \"measured\" | \"under\" | \"carried\" | \"not_recorded\" | \"tooth_absent\" | \"tooth_differs\";",
        "export type PerioComparedExamPayload = { exam_id: string, exam_on: string, };",
        "export type PerioComparisonCountsPayload = { sites_eligible: number, compared: number, deeper: number, shallower: number, unchanged: number, };",
        "export type PerioComparedSitePayload = { tooth: number, site: PerioSitePayload, depth_mm: number | null, depth_state: PerioDepthStatePayload, previous_depth_mm: number | null, previous_depth_state: PerioDepthStatePayload, change_mm: number | null, cal_mm: number | null, previous_cal_mm: number | null, cal_change_mm: number | null, };",
        "export type PerioComparedToothPayload = { tooth: number, compared: number, mean_change_tenths: number | null, };",
        "export type PerioComparisonPayload = { exam_id: string, exam_on: string, previous: PerioComparedExamPayload | null, counts: PerioComparisonCountsPayload, sites: Array<PerioComparedSitePayload>, teeth: Array<PerioComparedToothPayload>, };",
    ] {
        assert!(rendered.contains(declaration), "{declaration}");
    }
}

const TODAYS_VISIT_KEYS: [&str; 4] = [
    "appointment_id",
    "chart_id",
    "office_id",
    "provider_segments",
];

async fn todays_visit_body(office: &Office) -> Value {
    let session = cookie(&office.app, CLINICIAN).await;
    let reply = send(
        &office.app,
        get(&today_visit_path(&office.chart_id), &session),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()
}

type FlowStep = fn(&Db, &CommandRequest, &str) -> Result<String, prakari::commands::CommandError>;

fn flow_steps(db: &Db, appointment_id: &str, steps: &[FlowStep]) {
    for (position, step) in steps.iter().enumerate() {
        let key = format!("flow-{position}-{appointment_id}");
        step(
            db,
            &CommandRequest {
                user_id: CLINICIAN,
                idempotency_key: &key,
                request_hash: &key,
            },
            appointment_id,
        )
        .unwrap();
    }
}

#[tokio::test]
async fn todays_visit_is_the_afternoon_visit_when_the_morning_visit_is_checked_out() {
    let office = office().await;
    let patient_id = office.patient_id.clone();
    let (morning, afternoon) = office
        .store
        .call(move |db| {
            let morning = book_today(db, OFFICE, &patient_id, "morning");
            flow_steps(
                db,
                &morning,
                &[
                    schedule::mark_arrived,
                    schedule::seat_patient,
                    schedule::check_out,
                ],
            );
            let afternoon = book_between(
                db,
                OFFICE,
                &patient_id,
                "afternoon",
                ("15:00:00", "15:30:00"),
            );
            (morning, afternoon)
        })
        .await
        .unwrap();
    let body = todays_visit_body(&office).await;
    assert_ne!(morning, afternoon);
    assert_eq!(body["appointment_id"], afternoon);
    assert_eq!(
        body["provider_segments"][0]["starts_local"],
        format!("{SERVICE_DAY}T15:00:00")
    );
    let mut keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, TODAYS_VISIT_KEYS);
}

#[tokio::test]
async fn todays_visit_is_the_seated_morning_visit_over_a_later_afternoon_visit_that_has_started() {
    let office = office().await;
    let patient_id = office.patient_id.clone();
    let morning = office
        .store
        .call(move |db| {
            let morning = book_today(db, OFFICE, &patient_id, "morning");
            flow_steps(
                db,
                &morning,
                &[schedule::mark_arrived, schedule::seat_patient],
            );
            book_between(
                db,
                OFFICE,
                &patient_id,
                "afternoon",
                ("15:00:00", "15:30:00"),
            );
            morning
        })
        .await
        .unwrap();
    let body = todays_visit_body(&office).await;
    assert_eq!(body["appointment_id"], morning);
    assert_eq!(
        body["provider_segments"][0]["starts_local"],
        format!("{SERVICE_DAY}T09:00:00")
    );
}

#[tokio::test]
async fn todays_visit_is_null_when_the_chart_has_no_appointment_today() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let reply = send(
        &office.app,
        get(&today_visit_path(&office.chart_id), &session),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), Value::Null);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM appointment").await,
        0
    );
}

#[tokio::test]
async fn todays_visit_is_null_when_the_only_appointment_is_in_an_office_the_reader_cannot_view() {
    let office = office().await;
    let patient_id = office.patient_id.clone();
    let appointment_id = office
        .store
        .call(move |db| {
            open_other_office(db);
            let appointment_id = book_today(db, OTHER_OFFICE, &patient_id, "elsewhere");
            grant(
                db,
                LIMITED_READER,
                "Home desk",
                LIMITED_ROLE,
                "schedule.view",
                Some(OFFICE),
            );
            appointment_id
        })
        .await
        .unwrap();
    let session = cookie(&office.app, LIMITED_READER).await;
    let reply = send(
        &office.app,
        get(&today_visit_path(&office.chart_id), &session),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), Value::Null);
    assert_eq!(
        text(
            &office.store,
            "SELECT office_id FROM appointment WHERE id = ?1",
            &appointment_id,
        )
        .await,
        OTHER_OFFICE
    );
}

#[tokio::test]
async fn todays_visit_is_forbidden_without_schedule_view() {
    let office = office().await;
    let patient_id = office.patient_id.clone();
    office
        .store
        .call(move |db| {
            book_today(db, OFFICE, &patient_id, "today");
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let session = cookie(&office.app, CHART_ONLY).await;
    let reply = send(
        &office.app,
        get(&today_visit_path(&office.chart_id), &session),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert!(reply.json().get("office_id").is_none());
    assert!(reply.json().get("provider_segments").is_none());
    let denied = audits(&office.store, CHART_ONLY, "todays_visit").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("schedule.view"));
}

#[tokio::test]
async fn a_completed_procedure_with_no_edition_in_force_on_its_service_date_is_refused_and_writes_no_command()
 {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode \
                 (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(
                db,
                "UPDATE procedurecode_revision \
                 SET edition = 2027, effective_from = '2027-01-01'",
                [],
            );
        })
        .await
        .unwrap();
    let later = count(
        &office.store,
        "SELECT COUNT(*) FROM procedurecode_revision WHERE effective_from > '2026-11-03'",
    )
    .await;
    let in_force = count(
        &office.store,
        "SELECT COUNT(*) FROM procedurecode_revision WHERE effective_from <= '2026-11-03'",
    )
    .await;
    assert!(later > 0);
    assert_eq!(in_force, 0);
    let commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let procedures = count(&office.store, "SELECT COUNT(*) FROM procedure").await;
    let command = completed("complete_procedure", &office.chart_id, RESTORATION, "3");
    let reply = post_command(&office, &session, &office.chart_id, "no-edition", &command).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "no_code_edition");
    assert_eq!(
        reply.json()["message"],
        "No procedure codes are available for this date. Choose another entry date or add the codes."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        commands
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM procedure").await,
        procedures
    );
}

#[tokio::test]
async fn unset_entry_date_returns_the_core_refusal_and_rolls_back_the_entry() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let valid = finding(&office.chart_id, "missing", "28", None);
    let mut unset = finding(&office.chart_id, "missing", "29", None);
    unset["input"]["observed_on"] = json!("0001-01-01");
    let reply = post_commands(
        &office,
        &cookie,
        &office.chart_id,
        "unset-entry",
        &[valid, unset],
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "invalid_entry_date");
    assert_eq!(reply.json()["message"], "Choose a valid entry date.");
    let mut expected = before;
    *expected.get_mut("audit_event").unwrap() += 1;
    assert_eq!(stored_rows(&office.store).await, expected);
    assert_eq!(
        audits(&office.store, CLINICIAN, "record_finding").await,
        vec![(
            "failed".into(),
            None,
            "command".into(),
            Some(office.patient_id.clone())
        )]
    );
}

#[tokio::test]
async fn quick_line_missing_body_accepts_backdate_and_returns_unset_date_refusal() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    for (key, date, reason, status) in [
        (
            "backdated-ui",
            "2025-10-20",
            Some("congenital"),
            StatusCode::OK,
        ),
        ("unset-ui", "0001-01-01", None, StatusCode::CONFLICT),
    ] {
        let mut command = finding(&office.chart_id, "missing", "28", None);
        command["input"]["observed_on"] = json!(date);
        command["input"]["missing_reason"] = json!(reason);
        let reply = post_commands(&office, &cookie, &office.chart_id, key, &[command]).await;
        assert_eq!(reply.status, status, "{}", reply.json());
        if status == StatusCode::CONFLICT {
            assert_eq!(reply.json()["error"], "invalid_entry_date");
            assert_eq!(reply.json()["message"], "Choose a valid entry date.");
        }
    }
}

fn perio_readings_with(chart_id: &str, entry: Value) -> Value {
    json!({
        "command": "record_perio_readings",
        "input": { "chart_id": chart_id, "exam_on": SERVICE_DAY, "entries": [entry] }
    })
}

fn perio_entry(sites: &[&str], depth_mm: u8, fill_empty_only: bool) -> Value {
    let mut entry = json!({
        "teeth": { "first": 9, "last": 9 },
        "sites": sites,
        "depth_mm": depth_mm,
        "bleeding": null,
    });
    if fill_empty_only {
        entry["fill_empty_only"] = json!(true);
    }
    entry
}

#[tokio::test]
async fn an_under_threshold_entry_is_recorded_and_reported_with_the_mark_and_no_depth() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let entry = json!({
        "teeth": { "first": 9, "last": 9 },
        "sites": ["B"],
        "depth_mm": null,
        "bleeding": null,
        "under_threshold": true,
    });

    let reply = post_command(
        &office,
        &cookie,
        &chart,
        "under",
        &perio_readings_with(&chart, entry),
    )
    .await;

    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json()["perio_sites"],
        json!([{ "tooth": 9, "site": "B", "depth_mm": null, "under_threshold": true, "bleeding": null, "suppuration": null, "recession_mm": null }])
    );
}

#[tokio::test]
async fn a_band_by_a_recorder_without_correction_rights_records_the_empty_sites_and_reports_them_while_a_single_site_is_forbidden()
 {
    let office = office().await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Recorder",
                CHART_ONLY_ROLE,
                "chart.record",
                None,
            );
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CHART_ONLY).await;
    let chart = office.chart_id.clone();
    let first = post_command(
        &office,
        &cookie,
        &chart,
        "mb",
        &perio_readings_with(&chart, perio_entry(&["MB"], 6, false)),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let first_json = first.json();
    let exam_id = first_json["perio_exam_id"]
        .as_str()
        .expect("perio_exam_id returned on first perio reading");
    assert!(!exam_id.is_empty());
    assert_eq!(first_json["perio_exam_revision"], json!(1));
    assert_eq!(
        first_json["perio_sites"],
        json!([{ "tooth": 9, "site": "MB", "depth_mm": 6, "under_threshold": false, "bleeding": null, "suppuration": null, "recession_mm": null }])
    );

    let band = post_command(
        &office,
        &cookie,
        &chart,
        "band",
        &perio_readings_with(&chart, perio_entry(&["DB", "B", "MB"], 4, true)),
    )
    .await;
    assert_eq!(band.status, StatusCode::OK);
    let band_json = band.json();
    assert_eq!(band_json["perio_exam_id"], json!(exam_id));
    assert_eq!(band_json["perio_exam_revision"], json!(2));
    assert_eq!(
        band_json["perio_sites"],
        json!([
            { "tooth": 9, "site": "DB", "depth_mm": 4, "under_threshold": false, "bleeding": null, "suppuration": null, "recession_mm": null },
            { "tooth": 9, "site": "B", "depth_mm": 4, "under_threshold": false, "bleeding": null, "suppuration": null, "recession_mm": null }
        ])
    );
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_site WHERE tooth = 9 AND depth_mm = 4"
        )
        .await,
        2
    );
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_site WHERE tooth = 9 AND site = 'MB' AND depth_mm = 6"
        )
        .await,
        1
    );

    let again = post_command(
        &office,
        &cookie,
        &chart,
        "again",
        &perio_readings_with(&chart, perio_entry(&["DB", "B", "MB"], 5, true)),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.json()["error"], "perio_band_filled");
    assert_eq!(
        again.json()["message"],
        "#9 buccal sites already have readings; name a site to change one"
    );

    let single = post_command(
        &office,
        &cookie,
        &chart,
        "single",
        &perio_readings_with(&chart, perio_entry(&["MB"], 2, false)),
    )
    .await;
    assert_eq!(single.status, StatusCode::FORBIDDEN);
    assert_eq!(single.json()["error"], "forbidden");
}

#[tokio::test]
async fn a_refused_lingual_band_names_the_lingual_sites_and_every_tooth() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let entry = json!({
        "teeth": { "first": 9, "last": 10 },
        "sites": ["DL", "L", "ML"],
        "depth_mm": 3,
        "bleeding": null,
    });
    let filled = post_command(
        &office,
        &cookie,
        &chart,
        "fill",
        &perio_readings_with(&chart, entry.clone()),
    )
    .await;
    assert_eq!(filled.status, StatusCode::OK);
    let mut band = entry;
    band["fill_empty_only"] = json!(true);
    let refused = post_command(
        &office,
        &cookie,
        &chart,
        "band",
        &perio_readings_with(&chart, band),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(
        refused.json()["message"],
        "#9, #10 lingual sites already have readings; name a site to change one"
    );
}

#[tokio::test]
async fn plan_undo_ignores_an_undone_completion_but_refuses_a_live_completion() {
    for undo_completion in [false, true] {
        let office = office().await;
        let cookie = cookie(&office.app, CLINICIAN).await;
        let planned = post_command(
            &office,
            &cookie,
            &office.chart_id,
            "plan",
            &plan_item("fx-root-canal"),
        )
        .await;
        assert_eq!(planned.status, StatusCode::OK);
        let item_id = text(
            &office.store,
            "SELECT id FROM treatment_plan_item WHERE procedure_code_id = ?1",
            "fx-root-canal",
        )
        .await;
        let mut command = completed(
            "complete_procedure",
            &office.chart_id,
            "fx-root-canal",
            "18",
        );
        command["input"]["plan_item_id"] = json!(item_id);
        command["input"]["target"] = target("18", None);
        let completion =
            post_command(&office, &cookie, &office.chart_id, "complete", &command).await;
        assert_eq!(completion.status, StatusCode::OK, "{}", completion.json());
        if undo_completion {
            let undone = post_command(&office, &cookie, &office.chart_id, "undo-complete", &json!({
                "command": "undo", "undone_command_id": completion.json()["command_id"], "reason": "wrong entry"
            })).await;
            assert_eq!(undone.status, StatusCode::OK);
        }
        let undone = post_command(&office, &cookie, &office.chart_id, "undo-plan", &json!({
            "command": "undo", "undone_command_id": planned.json()["command_id"], "reason": "wrong entry"
        })).await;
        if undo_completion {
            assert_eq!(undone.status, StatusCode::OK);
        } else {
            assert_eq!(undone.status, StatusCode::CONFLICT);
            assert_eq!(undone.json()["error"], "stream_changed_after_command");
            assert_eq!(undone.json()["message"], CHANGED_AFTER_RECORDED_PLAN);
        }
    }
}

#[tokio::test]
async fn unknown_finding_type_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "unsupported", "28", None);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "unknown_finding_type");
    assert_eq!(reply.json()["message"], "Choose a supported finding.");
}

#[tokio::test]
async fn tooth_target_required_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = finding(&office.chart_id, "missing", "28", None);
    command["input"]["target"] = Value::Null;
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "tooth_target_required");
    assert_eq!(reply.json()["message"], "Choose a tooth for this finding.");
}

#[tokio::test]
async fn arch_target_required_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "existing_denture_full", "28", None);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "arch_target_required");
    assert_eq!(
        reply.json()["message"],
        "Choose the upper or lower arch for this finding."
    );
}

#[tokio::test]
async fn invalid_region_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = finding(&office.chart_id, "missing", "28", None);
    command["input"]["target"]["region_kind"] = json!("arch");
    command["input"]["target"]["region"] = json!("sideways");
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "invalid_region");
    assert_eq!(reply.json()["message"], "Choose a valid area of the mouth.");
}

#[tokio::test]
async fn surfaces_required_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "caries", "28", None);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "surfaces_required");
    assert_eq!(
        reply.json()["message"],
        "Choose at least one tooth surface for this finding."
    );
}

#[tokio::test]
async fn surfaces_not_allowed_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "missing", "28", Some("O"));
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "surfaces_not_allowed");
    assert_eq!(
        reply.json()["message"],
        "This finding applies to the whole tooth. Remove the surfaces."
    );
}

#[tokio::test]
async fn material_not_allowed_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = finding(&office.chart_id, "missing", "28", None);
    command["input"]["material"] = json!("amalgam");
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "material_not_allowed");
    assert_eq!(
        reply.json()["message"],
        "This finding does not take a material. Remove the material."
    );
}

#[tokio::test]
async fn alloy_not_allowed_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = finding(&office.chart_id, "existing_restoration", "28", Some("O"));
    command["input"]["alloy"] = json!("noble");
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "alloy_not_allowed");
    assert_eq!(
        reply.json()["message"],
        "Choose a metal material before adding an alloy."
    );
}

#[tokio::test]
async fn label_required_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = finding(&office.chart_id, "condition_other", "28", None);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "label_required");
    assert_eq!(
        reply.json()["message"],
        "Enter a description for this finding."
    );
}

#[tokio::test]
async fn missing_reason_not_allowed_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = finding(&office.chart_id, "caries", "28", Some("O"));
    command["input"]["missing_reason"] = json!("congenital");
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "missing_reason_not_allowed");
    assert_eq!(
        reply.json()["message"],
        "A missing-tooth reason is only allowed when recording a missing tooth."
    );
}

#[tokio::test]
async fn unknown_reference_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut command = completed("complete_procedure", &office.chart_id, RESTORATION, "3");
    command["input"]["provider_id"] = json!(UNKNOWN_CHART);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "unknown_reference");
    assert_eq!(
        reply.json()["message"],
        "A selected record could not be found. Select it again and retry."
    );
    assert_eq!(
        reply.json()["message"],
        "A selected record could not be found. Select it again and retry."
    );
}

#[tokio::test]
async fn no_entries_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = json!({"command": "record_perio_readings", "input": {"chart_id": office.chart_id, "exam_on": SERVICE_DAY, "entries": []}});
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "no_entries");
    assert_eq!(reply.json()["message"], "Enter at least one reading.");
}

#[tokio::test]
async fn no_sites_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = perio_readings_with(&office.chart_id, perio_entry(&[], 3, false));
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "no_sites");
    assert_eq!(
        reply.json()["message"],
        "Choose at least one site for the reading."
    );
}

#[tokio::test]
async fn nothing_to_set_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut entry = perio_entry(&["MB"], 3, false);
    entry["depth_mm"] = Value::Null;
    let command = perio_readings_with(&office.chart_id, entry);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "nothing_to_set");
    assert_eq!(
        reply.json()["message"],
        "Enter a depth, bleeding, suppuration, recession, mobility, furcation or mucogingival reading."
    );
}

#[tokio::test]
async fn invalid_tooth_range_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let mut entry = perio_entry(&["MB"], 3, false);
    entry["teeth"]["first"] = json!(0);
    let command = perio_readings_with(&office.chart_id, entry);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "invalid_tooth_range");
    assert_eq!(
        reply.json()["message"],
        "Choose a tooth range from 1 to 32, with the first tooth before the last."
    );
}

#[tokio::test]
async fn depth_out_of_range_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command = perio_readings_with(&office.chart_id, perio_entry(&["MB"], 16, false));
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "depth_out_of_range");
    assert_eq!(
        reply.json()["message"],
        "Enter a pocket depth from 0 to 15 mm."
    );
}

#[tokio::test]
async fn imported_chart_is_read_only_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "UPDATE chart SET role = 'imported', name = 'Imported chart' WHERE role = 'office'",
                []
            );
        })
        .await
        .unwrap();
    let command = finding(&office.chart_id, "missing", "28", None);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "imported_chart_is_read_only");
    assert_eq!(
        reply.json()["message"],
        "This imported chart is read-only. Open the office chart to make changes."
    );
}

#[tokio::test]
async fn a_reading_on_a_pontic_or_unerupted_tooth_returns_a_staff_sentence_naming_the_tooth() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    for (key, finding_type, tooth) in [
        ("pontic", "existing_pontic", "6"),
        ("unerupted", "unerupted", "16"),
    ] {
        let recorded = post_command(
            &office,
            &session,
            &office.chart_id,
            key,
            &finding(&office.chart_id, finding_type, tooth, None),
        )
        .await;
        assert_eq!(recorded.status, StatusCode::OK);
    }
    let on_pontic = post_command(
        &office,
        &session,
        &office.chart_id,
        "on-pontic",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(6, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_refusal(
        &on_pontic,
        "tooth_takes_no_readings",
        "#6 is a pontic and takes no perio readings.",
    );
    let on_unerupted = post_command(
        &office,
        &session,
        &office.chart_id,
        "on-unerupted",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(16, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_refusal(
        &on_unerupted,
        "tooth_takes_no_readings",
        "#16 is unerupted and takes no perio readings.",
    );
}

#[tokio::test]
async fn tooth_missing_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let missing = post_command(
        &office,
        &session,
        &office.chart_id,
        "missing",
        &finding(&office.chart_id, "missing", "9", None),
    )
    .await;
    assert_eq!(missing.status, StatusCode::OK);
    let command = perio_readings_with(&office.chart_id, perio_entry(&["MB"], 3, false));
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "tooth_missing");
    assert_eq!(
        reply.json()["message"],
        "That tooth is shown missing. Choose a tooth that is present."
    );
}

#[tokio::test]
async fn command_created_no_clinical_stream_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let command =
        json!({"command": "undo", "undone_command_id": UNKNOWN_CHART, "reason": "Wrong entry"});
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "command_created_no_clinical_stream");
    assert_eq!(
        reply.json()["message"],
        "That entry has no chart changes to undo."
    );
}

#[tokio::test]
async fn material_comes_from_plan_item_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let planned = post_command(
        &office,
        &session,
        &office.chart_id,
        "plan",
        &plan_item("fx-root-canal"),
    )
    .await;
    assert_eq!(planned.status, StatusCode::OK, "{}", planned.json());
    let item = text(
        &office.store,
        "SELECT id FROM treatment_plan_item WHERE procedure_code_id = ?1",
        "fx-root-canal",
    )
    .await;
    let mut command = completed("complete_procedure", &office.chart_id, "fx-root-canal", "3");
    command["input"]["plan_item_id"] = json!(item);
    command["input"]["material"] = json!("amalgam");
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "material_comes_from_plan_item");
    assert_eq!(
        reply.json()["message"],
        "This procedure uses the planned material and alloy. Remove the material and alloy from this entry."
    );
}

#[tokio::test]
async fn entry_entered_in_error_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &session,
        &office.chart_id,
        "complete",
        &completed("complete_procedure", &office.chart_id, "fx-root-canal", "3"),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());
    let procedure = text(
        &office.store,
        "SELECT id FROM procedure WHERE chart_id = ?1",
        &office.chart_id,
    )
    .await;
    let command = json!({"command": "enter_in_error", "stream": {"procedure": procedure}, "reason": "Wrong entry"});
    let corrected = post_command(&office, &session, &office.chart_id, "correct", &command).await;
    assert_eq!(corrected.status, StatusCode::OK);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "entry_entered_in_error");
    assert_eq!(
        reply.json()["message"],
        "That entry has already been marked as entered in error."
    );
}

#[tokio::test]
async fn plan_item_already_completed_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let planned = post_command(
        &office,
        &session,
        &office.chart_id,
        "plan",
        &plan_item("fx-root-canal"),
    )
    .await;
    assert_eq!(planned.status, StatusCode::OK, "{}", planned.json());
    let item = text(
        &office.store,
        "SELECT id FROM treatment_plan_item WHERE procedure_code_id = ?1",
        "fx-root-canal",
    )
    .await;
    let mut command = completed("complete_procedure", &office.chart_id, "fx-root-canal", "3");
    command["input"]["plan_item_id"] = json!(item);
    let completion = post_command(&office, &session, &office.chart_id, "complete", &command).await;
    assert_eq!(completion.status, StatusCode::OK);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "plan_item_already_completed");
    assert_eq!(
        reply.json()["message"],
        "That plan item is already completed."
    );
}

#[tokio::test]
async fn readings_already_undone_returns_a_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let first = post_command(
        &office,
        &session,
        &office.chart_id,
        "first",
        &perio_readings_with(&office.chart_id, perio_entry(&["MB"], 3, false)),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let added = post_command(
        &office,
        &session,
        &office.chart_id,
        "added",
        &perio_readings_with(&office.chart_id, perio_entry(&["B"], 4, false)),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK);
    let command = json!({"command": "undo", "undone_command_id": added.json()["command_id"], "reason": "Wrong entry"});
    let undone = post_command(&office, &session, &office.chart_id, "undo", &command).await;
    assert_eq!(undone.status, StatusCode::OK);
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "readings_already_undone");
    assert_eq!(
        reply.json()["message"],
        "Those readings have already been undone."
    );
}

async fn office_with_a_claimed_procedure() -> (Office, String, String, String) {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    office.store.call(|db| {
        execute!(db, "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')", (CHARGE_SCHEDULE, PRACTICE));
        execute!(db, "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2", (CHARGE_SCHEDULE, PRACTICE));
        execute!(db, "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) VALUES (?1, 'fx-root-canal', '2020-01-01', 10000)", [CHARGE_SCHEDULE]);
        execute!(db, "INSERT INTO carrier (id, practice_id, name) VALUES ('carrier', ?1, 'Carrier')", [PRACTICE]);
        execute!(db, "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES ('plan', ?1, 'carrier', 'Plan')", [PRACTICE]);
        execute!(db, "INSERT INTO role_permission (role_id, permission) SELECT id, 'claim.prepare' FROM role WHERE template_key = 'dds' AND NOT EXISTS (SELECT 1 FROM role_permission rp WHERE rp.role_id = role.id AND rp.permission = 'claim.prepare')", []);
    }).await.unwrap();
    let recorded = post_command(
        &office,
        &session,
        &office.chart_id,
        "complete",
        &completed("complete_procedure", &office.chart_id, "fx-root-canal", "3"),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let procedure = command_result(
        &office.store,
        recorded.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let claimed_procedure = procedure.clone();
    let chart = office.chart_id.clone();
    let claim_id = office.store.call(move |db| {
        execute!(db, "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) SELECT 'coverage', ?1, 'plan', patient.person_id, 'self', 'primary', '2020-01-01' FROM patient JOIN chart ON chart.patient_id = patient.id WHERE chart.id = ?1", [&chart]);
        prakari::claims::create_claim(db, &CommandRequest { user_id: CLINICIAN, idempotency_key: "claim", request_hash: "claim" }, &prakari::claims::NewClaim { chart_id: &chart, coverage_id: "coverage", procedure_ids: &[&claimed_procedure] }).unwrap()
    }).await.unwrap();
    (office, session, procedure, claim_id)
}

#[tokio::test]
async fn procedure_on_a_draft_claim_returns_a_staff_sentence() {
    let (office, session, procedure, _) = office_with_a_claimed_procedure().await;
    let command = json!({"command": "enter_in_error", "stream": {"procedure": procedure}, "reason": "Wrong entry"});
    let reply = post_command(
        &office,
        &session,
        &office.chart_id,
        "refusal-message",
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "procedure_on_draft_claim");
    assert_eq!(
        reply.json()["message"],
        "That procedure is on a draft claim, so it can't be undone or marked entered in error. Discard the claim first."
    );
}

#[tokio::test]
async fn procedure_on_a_discarded_claim_can_be_entered_in_error() {
    let (office, session, procedure, claim_id) = office_with_a_claimed_procedure().await;
    let command = json!({"command": "enter_in_error", "stream": {"procedure": procedure}, "reason": "Wrong entry"});
    let refused = post_command(
        &office,
        &session,
        &office.chart_id,
        "before-discard",
        &command,
    )
    .await;
    assert_eq!(refused.json()["error"], "procedure_on_draft_claim");
    office
        .store
        .call(move |db| {
            prakari::claims::discard_claim(
                db,
                &CommandRequest {
                    user_id: CLINICIAN,
                    idempotency_key: "discard",
                    request_hash: "discard",
                },
                &claim_id,
            )
            .unwrap();
        })
        .await
        .unwrap();
    let accepted = post_command(
        &office,
        &session,
        &office.chart_id,
        "after-discard",
        &command,
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK);
}

const ASSISTANT: &str = "01JA0000000000000000000015";
const FIRST_INSTANT: &str = "2026-11-04T02:00:00.000Z";

fn notes_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/notes")
}

fn add_note(body: &str) -> Value {
    json!({ "command": "add_note_revision", "body": body })
}

fn sign_note(note_id: &str, revision_hash: &str) -> Value {
    json!({ "command": "sign_note", "note_id": note_id, "revision_hash": revision_hash })
}

async fn read_notes(office: &Office, cookie: &str) -> Value {
    let reply = send(&office.app, get(&notes_path(&office.chart_id), cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()
}

async fn only_note(office: &Office, cookie: &str) -> Value {
    let notes = read_notes(office, cookie).await;
    assert_eq!(notes.as_array().unwrap().len(), 1);
    notes[0].clone()
}

async fn post_note(office: &Office, cookie: &str, key: &str, command: &Value) -> Reply {
    post_command(office, cookie, &office.chart_id, key, command).await
}

async fn add_procedure_code(office: &Office) {
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
                 VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
                (RESTORATION, PRACTICE),
            );
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
}

async fn add_assistant(office: &Office) {
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Assistant')",
                [ASSISTANT],
            );
            assign(db, ASSISTANT, "ast");
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_note_posted_through_chart_commands_is_read_back_with_its_visit_teeth_and_procedures() {
    let office = office().await;
    add_procedure_code(&office).await;
    let appointment_id = book_on(&office, OFFICE, "today").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let completed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "complete",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let procedure_id = text(
        &office.store,
        "SELECT id FROM procedure WHERE chart_id = ?1",
        &office.chart_id,
    )
    .await;
    let reply = post_note(
        &office,
        &cookie,
        "note",
        &json!({
            "command": "add_note_revision",
            "body": "S: sensitivity\nO: caries\nA: reversible pulpitis\nP: restore",
            "appointment_id": appointment_id,
            "teeth": ["3", "4"],
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["undoable"], false);
    assert_eq!(reply.json()["command_ids"].as_array().unwrap().len(), 1);
    let note_id = text(
        &office.store,
        "SELECT id FROM note WHERE chart_id = ?1",
        &office.chart_id,
    )
    .await;
    let event_id = text(
        &office.store,
        "SELECT revision_event_id FROM note WHERE id = ?1",
        &note_id,
    )
    .await;
    let hash = text(
        &office.store,
        "SELECT hash FROM chart_event WHERE id = ?1",
        &event_id,
    )
    .await;
    let body = "S: sensitivity\nO: caries\nA: reversible pulpitis\nP: restore";
    assert_eq!(
        read_notes(&office, &cookie).await,
        json!([{
            "id": note_id,
            "body": body,
            "revision_event_id": event_id,
            "revision_hash": hash,
            "recorded_at": FIRST_INSTANT,
            "author_name": "Dr. Grace",
            "provider_name": "Dr. Grace",
            "appointment_id": appointment_id,
            "teeth": ["3", "4"],
            "procedure_ids": [procedure_id],
            "signed": null,
            "allowed_actions": ["sign", "correct"],
            "revisions": [{
                "event_id": event_id,
                "body": body,
                "recorded_at": FIRST_INSTANT,
                "author_name": "Dr. Grace",
                "reason": null,
                "corrects_signed_event_id": null,
                "signed": null,
            }],
        }])
    );
}

#[tokio::test]
async fn signing_through_chart_commands_binds_the_revision_hash_the_client_read() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &cookie, "note", &add_note("Exam done.")).await;
    let note = only_note(&office, &cookie).await;
    let reply = post_note(
        &office,
        &cookie,
        "sign",
        &sign_note(
            note["id"].as_str().unwrap(),
            note["revision_hash"].as_str().unwrap(),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["undoable"], false);
    let signed = only_note(&office, &cookie).await;
    assert_eq!(
        signed["signed"],
        json!({ "signer_name": "Dr. Grace", "signed_at": FIRST_INSTANT })
    );
    assert_eq!(signed["allowed_actions"], json!(["correct"]));
    assert_eq!(
        text(
            &office.store,
            "SELECT signed_revision_event_id FROM note WHERE id = ?1",
            note["id"].as_str().unwrap()
        )
        .await,
        note["revision_event_id"].as_str().unwrap()
    );
}

#[tokio::test]
async fn signing_a_hash_that_is_not_a_revision_of_the_note_is_refused_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &cookie, "note", &add_note("Exam done.")).await;
    let note = only_note(&office, &cookie).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_note(
        &office,
        &cookie,
        "sign",
        &sign_note(note["id"].as_str().unwrap(), "not-the-hash"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "note_revision_not_found");
    assert_eq!(
        reply.json()["message"],
        "That note changed since it was shown. Reload the notes and sign again."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(only_note(&office, &cookie).await["signed"], Value::Null);
}

#[tokio::test]
async fn signing_a_signed_note_revision_again_is_refused_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &cookie, "note", &add_note("Exam done.")).await;
    let note = only_note(&office, &cookie).await;
    let sign = sign_note(
        note["id"].as_str().unwrap(),
        note["revision_hash"].as_str().unwrap(),
    );
    assert_eq!(
        post_note(&office, &cookie, "sign", &sign).await.status,
        StatusCode::OK
    );
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_note(&office, &cookie, "sign-again", &sign).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "note_already_signed");
    assert_eq!(
        reply.json()["message"],
        "That note is already signed. Correct the note to sign a new version."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
}

#[tokio::test]
async fn signing_an_old_signed_hash_keeps_the_signed_correction_on_the_card() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &cookie, "note", &add_note("Original.")).await;
    let original = only_note(&office, &cookie).await;
    let id = original["id"].as_str().unwrap();
    let first = sign_note(id, original["revision_hash"].as_str().unwrap());
    assert_eq!(
        post_note(&office, &cookie, "sign", &first).await.status,
        StatusCode::OK
    );
    let correction = json!({
        "command": "add_note_revision", "note_id": id, "body": "Corrected.", "reason": "wrong tooth"
    });
    assert_eq!(
        post_note(&office, &cookie, "correct", &correction)
            .await
            .status,
        StatusCode::OK
    );
    let corrected = only_note(&office, &cookie).await;
    let second = sign_note(id, corrected["revision_hash"].as_str().unwrap());
    assert_eq!(
        post_note(&office, &cookie, "sign-correction", &second)
            .await
            .status,
        StatusCode::OK
    );
    let signed = only_note(&office, &cookie).await;
    assert_eq!(signed["allowed_actions"], json!(["correct"]));

    let reply = post_note(&office, &cookie, "sign-old-hash", &first).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "note_already_signed");
    assert_eq!(only_note(&office, &cookie).await, signed);
}

#[tokio::test]
async fn correcting_a_signed_note_through_chart_commands_needs_a_reason_and_offers_sign_again() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &cookie, "note", &add_note("Original.")).await;
    let note = only_note(&office, &cookie).await;
    let note_id = note["id"].as_str().unwrap().to_string();
    post_note(
        &office,
        &cookie,
        "sign",
        &sign_note(&note_id, note["revision_hash"].as_str().unwrap()),
    )
    .await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    for (key, correction) in [
        (
            "no-reason",
            json!({ "command": "add_note_revision", "note_id": note_id, "body": "Fixed." }),
        ),
        (
            "blank-reason",
            json!({
                "command": "add_note_revision", "note_id": note_id, "body": "Fixed.", "reason": " "
            }),
        ),
    ] {
        let refused = post_note(&office, &cookie, key, &correction).await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(refused.json()["error"], "reason_required", "{key}");
        assert_eq!(
            refused.json()["message"],
            "Enter a reason for this change.",
            "{key}"
        );
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    let corrected = post_note(
        &office,
        &cookie,
        "correct",
        &json!({
            "command": "add_note_revision", "note_id": note_id, "body": "Fixed.",
            "reason": "wrong tooth"
        }),
    )
    .await;
    assert_eq!(corrected.status, StatusCode::OK);
    assert_eq!(corrected.json()["undoable"], false);
    let after = only_note(&office, &cookie).await;
    assert_eq!(after["body"], "Fixed.");
    assert_eq!(after["signed"], Value::Null);
    assert_eq!(after["allowed_actions"], json!(["sign", "correct"]));
    assert_eq!(after["revisions"].as_array().unwrap().len(), 2);
    assert_eq!(after["revisions"][0]["body"], "Original.");
    assert_eq!(
        after["revisions"][0]["signed"],
        json!({ "signer_name": "Dr. Grace", "signed_at": FIRST_INSTANT })
    );
    assert_eq!(after["revisions"][1]["signed"], Value::Null);
    assert_eq!(after["revisions"][1]["reason"], "wrong tooth");
    assert_eq!(
        after["revisions"][1]["corrects_signed_event_id"],
        text(
            &office.store,
            "SELECT signed_event_id FROM note WHERE id = ?1",
            &note_id
        )
        .await
    );
}

#[tokio::test]
async fn teeth_may_be_omitted_or_null_and_the_typescript_input_marks_them_optional() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    for (key, command) in [
        ("omitted", add_note("one")),
        (
            "null",
            json!({ "command": "add_note_revision", "body": "two", "teeth": null }),
        ),
    ] {
        let reply = post_note(&office, &cookie, key, &command).await;
        assert_eq!(reply.status, StatusCode::OK, "{key}");
    }
    let notes = read_notes(&office, &cookie).await;
    assert_eq!(notes[0]["teeth"], json!([]));
    assert_eq!(notes[1]["teeth"], json!([]));
    assert!(api::types_ts::render().contains(
        "{ \"command\": \"add_note_revision\", note_id?: string, body: string, appointment_id?: string, teeth?: Array<string>, reason?: string, }"
    ));
}

#[tokio::test]
async fn a_blank_note_is_refused_with_the_note_text_message() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_note(&office, &cookie, "blank", &add_note("  ")).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "note_body_required");
    assert_eq!(reply.json()["message"], "Enter the note text.");
    assert_eq!(count(&office.store, "SELECT COUNT(*) FROM note").await, 0);
}

#[tokio::test]
async fn a_note_naming_another_chart_or_an_unknown_visit_is_refused() {
    let office = office().await;
    let (other_chart, other_patient) = office
        .store
        .call(|db| open_chart(db, "other-person", "Grace"))
        .await
        .unwrap();
    let other_note = {
        let other_chart = other_chart.clone();
        office
            .store
            .call(move |db| {
                prakari::notes::add_note_revision(
                    db,
                    &CommandRequest {
                        user_id: CLINICIAN,
                        idempotency_key: "other-note",
                        request_hash: "other-note",
                    },
                    &prakari::notes::NewRevision::First {
                        chart_id: &other_chart,
                        body: "theirs",
                    },
                    &prakari::notes::RevisionDetails::default(),
                )
                .unwrap()
            })
            .await
            .unwrap()
    };
    let other_visit = {
        let other_patient = other_patient.clone();
        office
            .store
            .call(move |db| book_today(db, OFFICE, &other_patient, "other-visit"))
            .await
            .unwrap()
    };
    let cookie = cookie(&office.app, CLINICIAN).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    for (key, command) in [
        (
            "revise-foreign",
            json!({ "command": "add_note_revision", "note_id": other_note, "body": "mine now" }),
        ),
        ("sign-foreign", sign_note(&other_note, "any-hash")),
    ] {
        assert_chart_mismatch(&post_note(&office, &cookie, key, &command).await);
    }
    for (key, command) in [
        (
            "unknown-note",
            json!({ "command": "add_note_revision", "note_id": "missing", "body": "text" }),
        ),
        ("unknown-sign", sign_note("missing", "any-hash")),
        (
            "unknown-visit",
            json!({ "command": "add_note_revision", "body": "text", "appointment_id": "missing" }),
        ),
        (
            "foreign-visit",
            json!({
                "command": "add_note_revision", "body": "text", "appointment_id": other_visit
            }),
        ),
    ] {
        let reply = post_note(&office, &cookie, key, &command).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{key}");
        assert_eq!(reply.json()["error"], "not_found", "{key}");
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
}

#[tokio::test]
async fn writing_a_note_needs_note_write_and_signing_needs_note_sign() {
    let office = office().await;
    add_assistant(&office).await;
    let desk = cookie(&office.app, FRONT_DESK).await;
    let denied_write = post_note(&office, &desk, "desk-note", &add_note("text")).await;
    assert_eq!(denied_write.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_write.json()["error"], "forbidden");
    let denied = audits(&office.store, FRONT_DESK, "add_note_revision").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("note.write"));
    assert_eq!(denied[0].3.as_deref(), Some(office.patient_id.as_str()));
    let assistant = cookie(&office.app, ASSISTANT).await;
    let written = post_note(&office, &assistant, "asst-note", &add_note("text")).await;
    assert_eq!(written.status, StatusCode::OK);
    let clinician = cookie(&office.app, CLINICIAN).await;
    let note = only_note(&office, &clinician).await;
    let denied_sign = post_note(
        &office,
        &assistant,
        "asst-sign",
        &sign_note(
            note["id"].as_str().unwrap(),
            note["revision_hash"].as_str().unwrap(),
        ),
    )
    .await;
    assert_eq!(denied_sign.status, StatusCode::FORBIDDEN);
    let denied = audits(&office.store, ASSISTANT, "sign_note").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("note.sign"));
    assert_eq!(denied[0].3.as_deref(), Some(office.patient_id.as_str()));
    assert_eq!(only_note(&office, &clinician).await["signed"], Value::Null);
}

#[tokio::test]
async fn a_refused_command_after_a_note_in_one_entry_rolls_the_note_back() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_commands(
        &office,
        &cookie,
        &office.chart_id,
        "entry",
        &[
            add_note("rolled back"),
            bad_provider_procedure(&office.chart_id, RESTORATION),
        ],
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(count(&office.store, "SELECT COUNT(*) FROM note").await, 0);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        0
    );
}

#[tokio::test]
async fn replaying_a_note_idempotency_key_writes_the_note_once() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let first = post_note(&office, &cookie, "note", &add_note("once")).await;
    let second = post_note(&office, &cookie, "note", &add_note("once")).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(second.json(), first.json());
    assert_eq!(count(&office.store, "SELECT COUNT(*) FROM note").await, 1);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        1
    );
}

#[tokio::test]
async fn the_notes_read_needs_note_view_audits_one_read_and_finds_the_chart() {
    let office = office().await;
    let clinician = cookie(&office.app, CLINICIAN).await;
    post_note(&office, &clinician, "note", &add_note("text")).await;
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'chart_notes'"
        )
        .await,
        0
    );
    read_notes(&office, &clinician).await;
    let reads = audits(&office.store, CLINICIAN, "chart_notes").await;
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].0, "success");
    assert_eq!(reads[0].3.as_deref(), Some(office.patient_id.as_str()));
    let desk = cookie(&office.app, FRONT_DESK).await;
    let forbidden = send(&office.app, get(&notes_path(&office.chart_id), &desk)).await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let denied = audits(&office.store, FRONT_DESK, "chart_notes").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("note.view"));
    let unknown = send(&office.app, get(&notes_path(UNKNOWN_CHART), &clinician)).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_later_chart_mismatch_is_rejected_before_any_batch_command_runs() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let before = stored_rows(&office.store).await;
    let reply = post_commands(
        &office,
        &cookie,
        &office.chart_id,
        "mismatched-entry",
        &[
            finding(&office.chart_id, "missing", "16", None),
            finding(&other, "missing", "17", None),
        ],
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(stored_rows(&office.store).await, before);
    assert_eq!(
        audits(&office.store, CLINICIAN, "record_finding").await,
        Vec::new()
    );
}

fn history_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/history")
}

fn day_book_path(office_id: &str, date: &str) -> String {
    format!("/api/day-book?office_id={office_id}&date={date}")
}

fn record_history(kind: &str, name: &str, detail: Option<&str>) -> Value {
    json!({ "command": "record_history", "kind": kind, "name": name, "detail": detail })
}

fn revise_history(kind: &str, id: &str, name: &str, reason: &str) -> Value {
    json!({
        "command": "revise_history",
        "kind": kind,
        "id": id,
        "name": name,
        "detail": "revised detail",
        "reason": reason,
    })
}

fn history_entered_in_error(kind: &str, id: &str, reason: &str) -> Value {
    json!({ "command": "history_entered_in_error", "kind": kind, "id": id, "reason": reason })
}

async fn read_history(office: &Office, cookie: &str) -> Reply {
    send(&office.app, get(&history_path(&office.chart_id), cookie)).await
}

async fn record_allergy_through_api(
    office: &Office,
    cookie: &str,
    key: &str,
    name: &str,
) -> String {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &record_history("allergy", name, Some("hives")),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    read_history(office, cookie).await.json()["allergies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn recording_an_allergy_and_a_medication_through_the_commands_route_lists_them_in_the_history()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let empty = read_history(&office, &cookie).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(
        empty.json(),
        json!({
            "allergy_status": "unknown_history",
            "last_review": null,
            "allergies": [],
            "medications": [],
            "risk_flags": [],
            "vitals": [],
            "premed_taken_today": null,
            "acknowledgments": [],
        })
    );
    let allergy = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "allergy",
        &record_history("allergy", "Penicillin", Some("hives")),
    )
    .await;
    assert_eq!(allergy.status, StatusCode::OK);
    let medication = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "medication",
        &record_history("medication", "Aspirin", None),
    )
    .await;
    assert_eq!(medication.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(body["allergy_status"], "has_allergies");
    assert_eq!(body["last_review"], Value::Null);
    let allergies = body["allergies"].as_array().unwrap();
    assert_eq!(allergies.len(), 1);
    assert_eq!(
        allergies[0],
        json!({
            "id": allergies[0]["id"],
            "name": "Penicillin",
            "detail": "hives",
            "source": null,
            "status": "active",
            "provenance": "recorded",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "recorded_on": "2026-11-03",
            "recorded_by": "Dr. Grace",
            "allowed_actions": ["revise", "enter_in_error", "inactivate"],
            "superseded": [],
        })
    );
    let medications = body["medications"].as_array().unwrap();
    assert_eq!(medications.len(), 1);
    assert_eq!(medications[0]["name"], "Aspirin");
    assert_eq!(medications[0]["detail"], Value::Null);
    assert_eq!(medications[0]["source"], Value::Null);
}

#[tokio::test]
async fn recording_and_revising_a_medication_with_source_returns_it_and_recorded_on_in_history() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "med-source",
        &json!({
            "command": "record_history",
            "kind": "medication",
            "name": "Metformin",
            "detail": "500 mg twice daily",
            "source": "  Patient  ",
        }),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let medications = read_history(&office, &cookie).await.json()["medications"].clone();
    let list = medications.as_array().unwrap();
    assert_eq!(list.len(), 1);
    let id = list[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        list[0],
        json!({
            "id": id,
            "name": "Metformin",
            "detail": "500 mg twice daily",
            "source": "Patient",
            "status": "active",
            "provenance": "recorded",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "recorded_on": "2026-11-03",
            "recorded_by": "Dr. Grace",
            "allowed_actions": ["revise", "enter_in_error", "inactivate"],
            "superseded": [],
        })
    );
    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "med-revise-source",
        &json!({
            "command": "revise_history",
            "kind": "medication",
            "id": id,
            "name": "Metformin",
            "detail": "1000 mg daily",
            "source": "Pharmacy",
            "reason": "Verified with pharmacy",
        }),
    )
    .await;
    assert_eq!(revised.status, StatusCode::OK);
    let after_revise = read_history(&office, &cookie).await.json()["medications"][0].clone();
    assert_eq!(after_revise["detail"], "1000 mg daily");
    assert_eq!(after_revise["source"], "Pharmacy");
    assert_eq!(
        after_revise["superseded"],
        json!([{
            "name": "Metformin",
            "detail": "500 mg twice daily",
            "source": "Patient",
            "superseded_at": "2026-11-04T02:00:00.000Z",
            "reason": "Verified with pharmacy",
        }])
    );
    let cleared = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "med-clear-source",
        &json!({
            "command": "revise_history",
            "kind": "medication",
            "id": id,
            "name": "Metformin",
            "detail": "1000 mg daily",
            "source": null,
            "reason": "Source unconfirmed",
        }),
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK);
    let after_clear = read_history(&office, &cookie).await.json()["medications"][0].clone();
    assert_eq!(
        after_clear,
        json!({
            "id": id,
            "name": "Metformin",
            "detail": "1000 mg daily",
            "source": null,
            "status": "active",
            "provenance": "recorded",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "recorded_on": "2026-11-03",
            "recorded_by": "Dr. Grace",
            "allowed_actions": ["revise", "enter_in_error", "inactivate"],
            "superseded": [
                {
                    "name": "Metformin",
                    "detail": "500 mg twice daily",
                    "source": "Patient",
                    "superseded_at": "2026-11-04T02:00:00.000Z",
                    "reason": "Verified with pharmacy",
                },
                {
                    "name": "Metformin",
                    "detail": "1000 mg daily",
                    "source": "Pharmacy",
                    "superseded_at": "2026-11-04T02:00:00.000Z",
                    "reason": "Source unconfirmed",
                },
            ],
        })
    );
}

#[tokio::test]
async fn revising_an_entry_keeps_the_previous_version_in_the_history_with_its_reason() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let id = record_allergy_through_api(&office, &cookie, "allergy", "Penicillin").await;
    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise",
        &revise_history("allergy", &id, "Amoxicillin", "wrong drug"),
    )
    .await;
    assert_eq!(revised.status, StatusCode::OK);
    let allergies = read_history(&office, &cookie).await.json()["allergies"].clone();
    assert_eq!(allergies.as_array().unwrap().len(), 1);
    assert_eq!(allergies[0]["name"], "Amoxicillin");
    assert_eq!(allergies[0]["detail"], "revised detail");
    assert_eq!(
        allergies[0]["superseded"],
        json!([{
            "name": "Penicillin",
            "detail": "hives",
            "source": null,
            "superseded_at": "2026-11-04T02:00:00.000Z",
            "reason": "wrong drug",
        }])
    );
}

#[tokio::test]
async fn an_entry_entered_in_error_stays_listed_without_actions_and_cannot_be_corrected_again() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let id = record_allergy_through_api(&office, &cookie, "allergy", "Penicillin").await;
    let marked = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "error",
        &history_entered_in_error("allergy", &id, "wrong chart"),
    )
    .await;
    assert_eq!(marked.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(body["allergy_status"], "unknown_history");
    assert_eq!(body["allergies"][0]["status"], "entered_in_error");
    assert_eq!(body["allergies"][0]["allowed_actions"], json!([]));
    let again = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "error-again",
        &history_entered_in_error("allergy", &id, "still wrong"),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.json()["error"], "entry_entered_in_error");
    assert_eq!(
        again.json()["message"],
        "That entry has already been marked as entered in error."
    );
}

#[tokio::test]
async fn a_correction_without_a_reason_is_refused_with_the_reason_required_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let id = record_allergy_through_api(&office, &cookie, "allergy", "Penicillin").await;
    for (key, command) in [
        (
            "revise-blank",
            revise_history("allergy", &id, "Amoxicillin", " "),
        ),
        ("error-blank", history_entered_in_error("allergy", &id, "")),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(reply.json()["error"], "reason_required", "{key}");
        assert_eq!(
            reply.json()["message"],
            "Enter a reason for this change.",
            "{key}"
        );
    }
    let allergies = read_history(&office, &cookie).await.json()["allergies"].clone();
    assert_eq!(allergies[0]["name"], "Penicillin");
    assert_eq!(allergies[0]["superseded"], json!([]));
}

#[tokio::test]
async fn correcting_an_unknown_entry_is_not_found() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "unknown",
        &history_entered_in_error("allergy", UNKNOWN_CHART, "wrong chart"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn correcting_an_entry_of_another_chart_is_refused_as_a_chart_mismatch() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let foreign = post_command(
        &office,
        &cookie,
        &other,
        "foreign",
        &record_history("allergy", "Latex", None),
    )
    .await;
    assert_eq!(foreign.status, StatusCode::OK);
    let foreign_id = send(&office.app, get(&history_path(&other), &cookie))
        .await
        .json()["allergies"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (key, command) in [
        (
            "revise-foreign",
            revise_history("allergy", &foreign_id, "Rubber", "typo"),
        ),
        (
            "error-foreign",
            history_entered_in_error("allergy", &foreign_id, "typo"),
        ),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_chart_mismatch(&reply);
    }
    let kept = send(&office.app, get(&history_path(&other), &cookie))
        .await
        .json();
    assert_eq!(kept["allergies"][0]["name"], "Latex");
    assert_eq!(kept["allergies"][0]["superseded"], json!([]));
}

#[tokio::test]
async fn no_known_allergies_is_recorded_then_refused_while_an_allergy_is_active() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let nka = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "nka",
        &json!({ "command": "no_known_allergies" }),
    )
    .await;
    assert_eq!(nka.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(body["allergy_status"], "no_known_allergies");
    assert_eq!(
        body["last_review"],
        json!({
            "user_name": "Dr. Grace",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "lists": ["allergy"],
            "patient_confirmed": false,
            "at_visit": false,
        })
    );
    record_allergy_through_api(&office, &cookie, "allergy", "Penicillin").await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "nka-again",
        &json!({ "command": "no_known_allergies" }),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "active_allergies_on_chart");
    assert_eq!(
        refused.json()["message"],
        "This chart has active allergies. Review them before recording no known allergies."
    );
}

#[tokio::test]
async fn a_review_names_its_lists_in_the_last_review_without_claiming_no_known_allergies() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reviewed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "review",
        &json!({ "command": "review_history", "lists": ["allergy", "medication"] }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(body["allergy_status"], "unknown_history");
    assert_eq!(
        body["last_review"],
        json!({
            "user_name": "Dr. Grace",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "lists": ["allergy", "medication"],
            "patient_confirmed": false,
            "at_visit": false,
        })
    );
}

#[tokio::test]
async fn review_history_accepts_patient_confirmed_and_appointment_id_and_the_history_read_returns_both_flags()
 {
    let office = office().await;
    let appointment_id = book_on(&office, OFFICE, "review-visit").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reviewed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "review",
        &json!({
            "command": "review_history",
            "lists": ["allergy", "medication"],
            "patient_confirmed": true,
            "appointment_id": appointment_id,
        }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(
        body["last_review"],
        json!({
            "user_name": "Dr. Grace",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "lists": ["allergy", "medication"],
            "patient_confirmed": true,
            "at_visit": true,
        })
    );
}

#[tokio::test]
async fn review_history_without_the_new_fields_still_posts_and_reads_false() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reviewed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "review",
        &json!({ "command": "review_history", "lists": ["problem"] }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK);
    let body = read_history(&office, &cookie).await.json();
    assert_eq!(
        body["last_review"],
        json!({
            "user_name": "Dr. Grace",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "lists": ["problem"],
            "patient_confirmed": false,
            "at_visit": false,
        })
    );
}

#[tokio::test]
async fn a_review_naming_another_charts_visit_and_an_unknown_visit_get_the_same_answer() {
    let office = office().await;
    let other_visit = office
        .store
        .call(|db| {
            let (_chart_id, patient_id) = open_chart(db, "other-person", "Grace");
            book_today(db, OFFICE, &patient_id, "other-visit")
        })
        .await
        .unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let audits_before = count(&office.store, "SELECT COUNT(*) FROM audit_event").await;
    let foreign = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "foreign-visit",
        &json!({
            "command": "review_history",
            "lists": ["medication"],
            "patient_confirmed": true,
            "appointment_id": other_visit,
        }),
    )
    .await;
    let unknown = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "unknown-visit",
        &json!({
            "command": "review_history",
            "lists": ["medication"],
            "patient_confirmed": true,
            "appointment_id": "01JA0000000000000000000999",
        }),
    )
    .await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND);
    assert_eq!(foreign.json(), json!({ "error": "not_found" }));
    assert_eq!(unknown.status, foreign.status);
    assert_eq!(unknown.body, foreign.body);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM audit_event").await,
        audits_before + 2
    );
    assert_eq!(
        audits(&office.store, CLINICIAN, "review_history").await,
        vec![
            (
                "failed".to_string(),
                None,
                "command".to_string(),
                Some(office.patient_id.clone()),
            ),
            (
                "failed".to_string(),
                None,
                "command".to_string(),
                Some(office.patient_id.clone()),
            ),
        ]
    );
}

#[tokio::test]
async fn a_review_naming_no_lists_is_refused_with_a_staff_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "empty-review",
        &json!({ "command": "review_history", "lists": [] }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "nothing_to_review");
    assert_eq!(
        reply.json()["message"],
        "Choose at least one list to review."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        0
    );
}

#[tokio::test]
async fn history_commands_are_not_undoable() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let recorded = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "allergy",
        &record_history("allergy", "Penicillin", None),
    )
    .await;
    assert_eq!(recorded.json()["undoable"], false);
    let id = read_history(&office, &cookie).await.json()["allergies"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (key, command) in [
        (
            "revise",
            revise_history("allergy", &id, "Amoxicillin", "wrong drug"),
        ),
        (
            "review",
            json!({ "command": "review_history", "lists": ["problem"] }),
        ),
        (
            "error",
            history_entered_in_error("allergy", &id, "wrong chart"),
        ),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::OK, "{key}");
        assert_eq!(reply.json()["undoable"], false, "{key}");
    }
    let nka = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "nka",
        &json!({ "command": "no_known_allergies" }),
    )
    .await;
    assert_eq!(nka.status, StatusCode::OK);
    assert_eq!(nka.json()["undoable"], false);
}

#[tokio::test]
async fn replaying_a_history_command_with_the_same_key_adds_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let command = record_history("medication", "Aspirin", None);
    let first = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    let second = post_command(&office, &cookie, &office.chart_id, "once", &command).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(second.json(), first.json());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM medication").await,
        1
    );
}

#[tokio::test]
async fn front_desk_cannot_record_review_or_read_the_history() {
    let office = office().await;
    let cookie = cookie(&office.app, FRONT_DESK).await;
    for (key, command) in [
        ("record", record_history("allergy", "Penicillin", None)),
        (
            "review",
            json!({ "command": "review_history", "lists": ["allergy"] }),
        ),
        ("nka", json!({ "command": "no_known_allergies" })),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{key}");
        assert_eq!(reply.json()["error"], "forbidden", "{key}");
    }
    let read = read_history(&office, &cookie).await;
    assert_eq!(read.status, StatusCode::FORBIDDEN);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        0
    );
}

#[tokio::test]
async fn the_history_of_an_unknown_chart_is_not_found() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = send(&office.app, get(&history_path(UNKNOWN_CHART), &cookie)).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_day_book_payload_flags_a_medical_alert_only_for_a_patient_with_an_active_allergy() {
    let office = office().await;
    book_on(&office, OFFICE, "today").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let path = day_book_path(OFFICE, SERVICE_DAY);
    let clear = send(&office.app, get(&path, &cookie)).await;
    assert_eq!(clear.status, StatusCode::OK);
    assert_eq!(clear.json()["appointments"][0]["medical_alert"], false);
    record_allergy_through_api(&office, &cookie, "allergy", "Penicillin").await;
    let alert = send(&office.app, get(&path, &cookie)).await;
    assert_eq!(alert.json()["appointments"][0]["medical_alert"], true);
}

#[tokio::test]
async fn revising_a_procedure_without_a_tooth_or_region_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "numbering_system": null,
            "tooth": null,
            "surfaces": null,
            "region_kind": null,
            "region": null,
        }),
        "exactly_one_tooth_or_region",
        "Choose either a tooth or a region for this procedure.",
    )
    .await;
}

#[tokio::test]
async fn revising_a_procedure_with_both_a_tooth_and_region_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "numbering_system": "universal",
            "tooth": "14",
            "surfaces": null,
            "region_kind": "quadrant",
            "region": "upper_right",
        }),
        "exactly_one_tooth_or_region",
        "Choose either a tooth or a region for this procedure.",
    )
    .await;
}

async fn assert_invalid_revision_target(target: Value, code: &str, message: &str) {
    let office = office().await;
    office.store.call(|db| {
        execute!(
            db,
            "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
             VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
            (RESTORATION, PRACTICE),
        );
        execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
    }).await.unwrap();
    let cookie = cookie(&office.app, CLINICIAN).await;
    let completed = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "complete",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let procedure_id = command_result(
        &office.store,
        completed.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let before_events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let before_commands = count(&office.store, "SELECT COUNT(*) FROM command").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise",
        &json!({
            "command": "revise_procedure",
            "procedure_id": procedure_id,
            "target": target,
            "reason": "reason",
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let body = reply.json();
    assert_eq!(body["error"], code);
    assert_eq!(body["message"], message);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        before_events
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM command").await,
        before_commands
    );
    let target = office.store.call(move |db| {
        db.conn().query_row(
            "SELECT tooth, surfaces, region_kind, region FROM anatomical_target WHERE procedure_id = ?1",
            [&procedure_id],
            |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?, row.get::<_, Option<String>>(3)?)),
        ).unwrap()
    }).await.unwrap();
    assert_eq!(
        target,
        (Some("3".to_string()), Some("O".to_string()), None, None)
    );
}

#[tokio::test]
async fn revising_a_procedure_with_surfaces_but_no_tooth_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "tooth": null,
            "surfaces": "O",
            "numbering_system": "universal",
            "region_kind": "arch",
            "region": "upper",
        }),
        "surfaces_without_tooth",
        "Choose a tooth for these surfaces.",
    )
    .await;
}

#[tokio::test]
async fn revising_a_procedure_with_a_region_kind_but_no_name_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "tooth": null,
            "surfaces": null,
            "numbering_system": "universal",
            "region_kind": "arch",
            "region": null,
        }),
        "region_name_required",
        "Choose the area of the mouth for this procedure.",
    )
    .await;
}

#[tokio::test]
async fn revising_a_procedure_with_a_region_name_but_no_kind_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "tooth": "14",
            "surfaces": null,
            "numbering_system": "universal",
            "region_kind": null,
            "region": "upper_right",
        }),
        "region_name_not_allowed",
        "Remove the area name for this procedure.",
    )
    .await;
}

#[tokio::test]
async fn revising_a_procedure_with_no_numbering_system_returns_a_staff_sentence_and_writes_nothing()
{
    assert_invalid_revision_target(
        json!({
            "tooth": "14",
            "surfaces": null,
            "numbering_system": null,
            "region_kind": null,
            "region": null,
        }),
        "numbering_system_required",
        "Choose a tooth numbering system for this procedure.",
    )
    .await;
}

#[tokio::test]
async fn revising_a_procedure_with_an_unknown_region_kind_returns_a_staff_sentence_and_writes_nothing()
 {
    assert_invalid_revision_target(
        json!({
            "tooth": null,
            "surfaces": null,
            "numbering_system": "universal",
            "region_kind": "room",
            "region": null,
        }),
        "invalid_region",
        "Choose a valid area of the mouth.",
    )
    .await;
}

async fn command_status(office: &Office, cookie: &str, key: &str, command: &Value) -> Reply {
    post_command(office, cookie, &office.chart_id, key, command).await
}

fn risk_flag_command(flag: &str, detail: Option<&str>) -> Value {
    record_history("risk_flag", flag, detail)
}

#[tokio::test]
async fn risk_flags_and_vitals_are_recorded_through_the_commands_route_and_listed_with_their_stamps()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    for (key, command) in [
        ("asa", risk_flag_command("asa", Some("III"))),
        (
            "premed",
            risk_flag_command("premedication", Some("amoxicillin 2 g")),
        ),
        ("vitals", record_history("vital_sign", "128/82", Some("64"))),
    ] {
        let reply = command_status(&office, &cookie, key, &command).await;
        assert_eq!(reply.status, StatusCode::OK, "{key}");
        assert_eq!(reply.json()["undoable"], false, "{key}");
    }
    let body = read_history(&office, &cookie).await.json();
    let flags = body["risk_flags"].as_array().unwrap();
    assert_eq!(
        flags[0],
        json!({
            "id": flags[0]["id"],
            "name": "asa",
            "detail": "III",
            "source": null,
            "status": "active",
            "provenance": "recorded",
            "recorded_at": "2026-11-04T02:00:00.000Z",
            "recorded_on": "2026-11-03",
            "recorded_by": "Dr. Grace",
            "allowed_actions": ["revise", "enter_in_error", "inactivate"],
            "superseded": [],
        })
    );
    assert_eq!(flags[1]["name"], "premedication");
    assert_eq!(flags[1]["detail"], "amoxicillin 2 g");
    let vitals = body["vitals"].as_array().unwrap();
    assert_eq!(vitals.len(), 1);
    assert_eq!(vitals[0]["name"], "128/82");
    assert_eq!(vitals[0]["detail"], "64");
    assert_eq!(vitals[0]["recorded_on"], "2026-11-03");
    assert_eq!(body["premed_taken_today"], Value::Null);
}

#[tokio::test]
async fn premed_taken_is_posted_as_a_command_and_read_back_with_who_and_when() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    command_status(
        &office,
        &cookie,
        "premed",
        &risk_flag_command("premedication", Some("amoxicillin 2 g")),
    )
    .await;
    let taken = command_status(
        &office,
        &cookie,
        "taken",
        &json!({ "command": "premed_taken" }),
    )
    .await;
    assert_eq!(taken.status, StatusCode::OK);
    assert_eq!(taken.json()["undoable"], false);
    assert_eq!(
        read_history(&office, &cookie).await.json()["premed_taken_today"],
        json!({ "user_name": "Dr. Grace", "recorded_at": "2026-11-04T02:00:00.000Z" })
    );
}

#[tokio::test]
async fn premed_taken_without_an_active_premed_flag_returns_a_staff_sentence_and_writes_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = command_status(
        &office,
        &cookie,
        "taken",
        &json!({ "command": "premed_taken" }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "no_active_premed_flag");
    assert_eq!(
        reply.json()["message"],
        "This chart has no active premedication flag."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        0
    );
}

#[tokio::test]
async fn inactivating_an_entry_through_the_commands_route_ends_it_and_is_not_undoable() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    command_status(
        &office,
        &cookie,
        "flag",
        &risk_flag_command("pregnancy", Some("due Mar 2027")),
    )
    .await;
    let id = read_history(&office, &cookie).await.json()["risk_flags"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let ended = command_status(
        &office,
        &cookie,
        "end",
        &json!({ "command": "history_inactivated", "kind": "risk_flag", "id": id, "reason": "delivered" }),
    )
    .await;
    assert_eq!(ended.status, StatusCode::OK);
    assert_eq!(ended.json()["undoable"], false);
    let entry = read_history(&office, &cookie).await.json()["risk_flags"][0].clone();
    assert_eq!(entry["status"], "inactive");
    assert_eq!(entry["allowed_actions"], json!(["enter_in_error"]));
    let again = command_status(
        &office,
        &cookie,
        "end-again",
        &json!({ "command": "history_inactivated", "kind": "risk_flag", "id": id, "reason": "delivered" }),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.json()["error"], "entry_inactive");
}

#[tokio::test]
async fn inactivating_without_a_reason_returns_the_reason_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    command_status(
        &office,
        &cookie,
        "flag",
        &risk_flag_command("pregnancy", None),
    )
    .await;
    let id = read_history(&office, &cookie).await.json()["risk_flags"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let reply = command_status(
        &office,
        &cookie,
        "end",
        &json!({ "command": "history_inactivated", "kind": "risk_flag", "id": id, "reason": " " }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "reason_required");
}

#[tokio::test]
async fn the_new_kind_refusals_reach_staff_through_the_commands_route_and_write_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    command_status(
        &office,
        &cookie,
        "asa",
        &risk_flag_command("asa", Some("II")),
    )
    .await;
    let events_before = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    for (key, command, code, message) in [
        (
            "bp",
            record_history("vital_sign", "301/80", None),
            "invalid_blood_pressure",
            "Enter blood pressure as systolic/diastolic, such as 120/80, with a systolic of 50 to 300 and a diastolic of 20 to 200.",
        ),
        (
            "flipped",
            record_history("vital_sign", "80/120", None),
            "diastolic_not_below_systolic",
            "The top number should be higher than the bottom one.",
        ),
        (
            "equal",
            record_history("vital_sign", "90/90", None),
            "diastolic_not_below_systolic",
            "The top number should be higher than the bottom one.",
        ),
        (
            "pulse",
            record_history("vital_sign", "120/80", Some("251")),
            "invalid_pulse",
            "Enter the pulse as a whole number from 20 to 250 beats per minute.",
        ),
        (
            "class",
            risk_flag_command("asa", Some("VII")),
            "invalid_asa_class",
            "Choose an ASA class from I to VI.",
        ),
        (
            "tobacco",
            risk_flag_command("tobacco", Some("heavy")),
            "invalid_tobacco_detail",
            "Tobacco is never, former, <10/day or 10+/day.",
        ),
        (
            "hba1c",
            risk_flag_command("diabetes", Some("7.25")),
            "invalid_hba1c",
            "Diabetes is none, hba1c unknown, or the HbA1c percent, for example 7.2.",
        ),
        (
            "regimen",
            risk_flag_command("premedication", None),
            "premed_regimen_required",
            "Enter the premedication regimen.",
        ),
        (
            "flag",
            risk_flag_command("smoker", None),
            "unknown_risk_flag",
            "Choose a supported risk flag.",
        ),
        (
            "second",
            risk_flag_command("asa", Some("III")),
            "risk_flag_already_active",
            "This chart already has that risk flag. Revise it or end it first.",
        ),
    ] {
        let reply = command_status(&office, &cookie, key, &command).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(reply.json()["error"], code, "{key}");
        assert_eq!(reply.json()["message"], message, "{key}");
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events_before
    );
}

#[tokio::test]
async fn a_review_may_name_the_risk_flag_list_through_the_commands_route() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = command_status(
        &office,
        &cookie,
        "review",
        &json!({ "command": "review_history", "lists": ["risk_flag"] }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        read_history(&office, &cookie).await.json()["last_review"]["lists"],
        json!(["risk_flag"])
    );
}

#[tokio::test]
async fn front_desk_cannot_record_flags_or_vitals_take_a_premed_or_inactivate() {
    let office = office().await;
    let cookie = cookie(&office.app, FRONT_DESK).await;
    for (key, command) in [
        ("flag", risk_flag_command("pregnancy", None)),
        ("vitals", record_history("vital_sign", "120/80", None)),
        ("taken", json!({ "command": "premed_taken" })),
        (
            "end",
            json!({ "command": "history_inactivated", "kind": "risk_flag", "id": UNKNOWN_CHART, "reason": "x" }),
        ),
    ] {
        let reply = command_status(&office, &cookie, key, &command).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{key}");
        assert_eq!(reply.json()["error"], "forbidden", "{key}");
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        0
    );
}

#[tokio::test]
async fn the_day_book_payload_flags_a_medical_alert_for_an_active_risk_flag() {
    let office = office().await;
    book_on(&office, OFFICE, "today").await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let path = day_book_path(OFFICE, SERVICE_DAY);
    let clear = send(&office.app, get(&path, &cookie)).await;
    assert_eq!(clear.json()["appointments"][0]["medical_alert"], false);
    command_status(
        &office,
        &cookie,
        "flag",
        &risk_flag_command("pregnancy", None),
    )
    .await;
    let alert = send(&office.app, get(&path, &cookie)).await;
    assert_eq!(alert.json()["appointments"][0]["medical_alert"], true);
}

fn summary_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/summary")
}

fn accept_plan_item(plan_item_id: &str) -> Value {
    json!({ "command": "accept_plan_item", "plan_item_id": plan_item_id })
}

fn set_plan_item_referred(plan_item_id: &str, referred: bool) -> Value {
    json!({ "command": "set_plan_item_referred", "plan_item_id": plan_item_id, "referred": referred })
}

fn decline_plan_item(
    plan_item_id: &str,
    reason: Option<&str>,
    follow_up_on: Option<&str>,
) -> Value {
    let mut command = json!({ "command": "decline_plan_item", "plan_item_id": plan_item_id });
    if let Some(reason) = reason {
        command["reason"] = json!(reason);
    }
    if let Some(follow_up_on) = follow_up_on {
        command["follow_up_on"] = json!(follow_up_on);
    }
    command
}

async fn plan_item_ids(office: &Office, cookie: &str, chart_id: &str) -> Vec<String> {
    let reply = send(&office.app, get(&summary_path(chart_id), cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()["plan"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["plan_item_id"].as_str().unwrap().to_string())
        .collect()
}

async fn summary_item(office: &Office, cookie: &str, plan_item_id: &str) -> Value {
    let reply = send(&office.app, get(&summary_path(&office.chart_id), cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()["plan"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["plan_item_id"] == plan_item_id)
        .unwrap()
        .clone()
}

async fn planned_office() -> (Office, String, String) {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "plan",
        &plan_item("fx-root-canal"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let item = plan_item_ids(&office, &cookie, &office.chart_id)
        .await
        .remove(0);
    (office, cookie, item)
}

#[tokio::test]
async fn accepting_a_plan_item_through_chart_commands_moves_it_to_accepted_and_offers_only_decline()
{
    let (office, cookie, item) = planned_office().await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "accept",
        &accept_plan_item(&item),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["undoable"], false);
    assert_eq!(reply.json()["command_ids"].as_array().unwrap().len(), 1);
    let shown = summary_item(&office, &cookie, &item).await;
    assert_eq!(shown["status"], "accepted");
    assert_eq!(
        shown["decision"],
        json!({
            "decision": "accepted",
            "reason": null,
            "follow_up_on": null,
            "decided_on": SERVICE_DAY,
        })
    );
    assert_eq!(shown["allowed_actions"], json!(["decline", "refer"]));
}

#[tokio::test]
async fn declining_a_plan_item_through_chart_commands_records_the_reason_and_follow_up_date() {
    let (office, cookie, item) = planned_office().await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline",
        &decline_plan_item(&item, Some("finances"), Some("2027-03-01")),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["undoable"], false);
    let shown = summary_item(&office, &cookie, &item).await;
    assert_eq!(shown["status"], "declined");
    assert_eq!(
        shown["decision"],
        json!({
            "decision": "declined",
            "reason": "finances",
            "follow_up_on": "2027-03-01",
            "decided_on": SERVICE_DAY,
        })
    );
    assert_eq!(shown["allowed_actions"], json!(["accept", "refer"]));
}

#[tokio::test]
async fn declining_without_a_reason_or_follow_up_date_sends_null_for_both() {
    let (office, cookie, item) = planned_office().await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline",
        &decline_plan_item(&item, None, None),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let shown = summary_item(&office, &cookie, &item).await;
    assert_eq!(shown["decision"]["reason"], Value::Null);
    assert_eq!(shown["decision"]["follow_up_on"], Value::Null);
}

#[tokio::test]
async fn a_follow_up_that_is_not_a_date_is_a_malformed_body_and_writes_nothing() {
    let (office, cookie, item) = planned_office().await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline",
        &decline_plan_item(&item, None, Some("next spring")),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "malformed_body");
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
}

#[tokio::test]
async fn deciding_twice_the_same_way_is_refused_with_a_staff_sentence() {
    let (office, cookie, item) = planned_office().await;
    post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline",
        &decline_plan_item(&item, None, None),
    )
    .await;
    let declined = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline-again",
        &decline_plan_item(&item, None, None),
    )
    .await;
    assert_eq!(declined.status, StatusCode::CONFLICT);
    assert_eq!(declined.json()["error"], "plan_item_not_declinable");
    assert_eq!(
        declined.json()["message"],
        "That plan item is already declined."
    );
    post_command(
        &office,
        &cookie,
        &office.chart_id,
        "accept",
        &accept_plan_item(&item),
    )
    .await;
    let accepted = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "accept-again",
        &accept_plan_item(&item),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::CONFLICT);
    assert_eq!(accepted.json()["error"], "plan_item_not_acceptable");
    assert_eq!(
        accepted.json()["message"],
        "That plan item cannot be accepted."
    );
}

async fn plan_three_items() -> (Office, String, Vec<String>) {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    for (key, code) in [
        ("plan-1", "fx-root-canal"),
        ("plan-2", "fx-bridge-retainer"),
        ("plan-3", "fx-root-canal"),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &plan_item(code)).await;
        assert_eq!(reply.status, StatusCode::OK);
    }
    let ids = plan_item_ids(&office, &cookie, &office.chart_id).await;
    assert_eq!(ids.len(), 3);
    (office, cookie, ids)
}

async fn item_statuses(office: &Office, cookie: &str, ids: &[String]) -> Vec<String> {
    let mut statuses = Vec::new();
    for id in ids {
        let shown = summary_item(office, cookie, id).await;
        statuses.push(shown["status"].as_str().unwrap().to_string());
    }
    statuses
}

#[tokio::test]
async fn accepting_several_plan_items_in_one_batch_accepts_them_all() {
    let (office, cookie, ids) = plan_three_items().await;
    let commands: Vec<Value> = ids.iter().map(|id| accept_plan_item(id)).collect();
    let reply = post_commands(&office, &cookie, &office.chart_id, "accept-all", &commands).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["command_ids"].as_array().unwrap().len(), 3);
    assert_eq!(
        item_statuses(&office, &cookie, &ids).await,
        ["accepted", "accepted", "accepted"]
    );
}

#[tokio::test]
async fn a_batch_of_accepts_with_one_item_no_longer_acceptable_accepts_nothing_and_a_valid_batch_then_succeeds()
 {
    let (office, cookie, ids) = plan_three_items().await;
    let taken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "accept-middle",
        &accept_plan_item(&ids[1]),
    )
    .await;
    assert_eq!(taken.status, StatusCode::OK);
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let commands: Vec<Value> = ids.iter().map(|id| accept_plan_item(id)).collect();
    let refused = post_commands(&office, &cookie, &office.chart_id, "accept-all", &commands).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "plan_item_not_acceptable");
    assert_eq!(
        refused.json()["message"],
        "That plan item cannot be accepted."
    );
    assert_eq!(
        item_statuses(&office, &cookie, &ids).await,
        ["proposed", "accepted", "proposed"]
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    let rest = [accept_plan_item(&ids[0]), accept_plan_item(&ids[2])];
    let retry = post_commands(&office, &cookie, &office.chart_id, "accept-rest", &rest).await;
    assert_eq!(retry.status, StatusCode::OK);
    assert_eq!(
        item_statuses(&office, &cookie, &ids).await,
        ["accepted", "accepted", "accepted"]
    );
}

fn with_expected(mut command: Value, fee_cents: i64, patient_cents: i64) -> Value {
    command["expected_fee_cents"] = json!(fee_cents);
    command["expected_patient_cents"] = json!(patient_cents);
    command
}

#[tokio::test]
async fn a_batch_whose_second_item_changed_its_estimate_since_it_was_shown_accepts_none_and_says_so()
 {
    let (office, cookie, ids) = plan_three_items().await;
    insert_primary_coverage(&office).await;
    let shown = summary_item(&office, &cookie, &ids[2]).await;
    let fee_cents = shown["fee_cents"].as_i64().unwrap();
    let patient_cents = shown["estimate"]["patient_cents"].as_i64().unwrap();
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let commands = [
        accept_plan_item(&ids[0]),
        with_expected(accept_plan_item(&ids[2]), fee_cents, patient_cents + 1),
        accept_plan_item(&ids[1]),
    ];
    let refused = post_commands(&office, &cookie, &office.chart_id, "accept-all", &commands).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "plan_estimate_changed");
    assert_eq!(
        refused.json()["message"],
        "The fee or estimate changed since it was shown, so nothing was recorded. Choose it again to see the current figures."
    );
    assert_eq!(
        item_statuses(&office, &cookie, &ids).await,
        ["proposed", "proposed", "proposed"]
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    let matching = [
        accept_plan_item(&ids[0]),
        with_expected(accept_plan_item(&ids[2]), fee_cents, patient_cents),
    ];
    let retry = post_commands(&office, &cookie, &office.chart_id, "accept-two", &matching).await;
    assert_eq!(retry.status, StatusCode::OK);
}

async fn deciding_figures(office: &Office, cookie: &str, deciding: &[&str]) -> Vec<(i64, i64)> {
    let path = if deciding.is_empty() {
        summary_path(&office.chart_id)
    } else {
        format!(
            "{}?deciding={}",
            summary_path(&office.chart_id),
            deciding.join(",")
        )
    };
    let reply = send(&office.app, get(&path, cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()["plan"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["estimate"].is_object())
        .map(|item| {
            (
                item["fee_cents"].as_i64().unwrap(),
                item["estimate"]["patient_cents"].as_i64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_batch_accept_with_a_declined_item_is_priced_with_every_decided_item_open_and_is_accepted()
 {
    let (office, cookie, ids) = plan_three_items().await;
    insert_primary_coverage(&office).await;
    let declined = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "decline-first",
        &decline_plan_item(&ids[0], Some("not now"), None),
    )
    .await;
    assert_eq!(declined.status, StatusCode::OK);
    assert_eq!(
        deciding_figures(&office, &cookie, &[]).await,
        [(10_000, 2_000), (10_000, 2_800)]
    );
    let deciding = [ids[0].as_str(), ids[2].as_str()];
    assert_eq!(
        deciding_figures(&office, &cookie, &deciding).await,
        [(10_000, 2_800), (10_000, 2_000)]
    );

    let commands = [
        with_expected(accept_plan_item(&ids[0]), 10_000, 2_800),
        with_expected(accept_plan_item(&ids[2]), 10_000, 2_000),
    ];
    let accepted =
        post_commands(&office, &cookie, &office.chart_id, "accept-both", &commands).await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(
        item_statuses(&office, &cookie, &ids).await,
        ["accepted", "proposed", "accepted"]
    );
    assert_eq!(
        deciding_figures(&office, &cookie, &[]).await,
        [(10_000, 2_800), (10_000, 2_000)]
    );
}

#[tokio::test]
async fn a_plan_decision_with_a_misspelled_expected_figure_is_still_refused_as_an_unknown_field() {
    let (office, cookie, ids) = plan_three_items().await;
    for command in [
        accept_plan_item(&ids[0]),
        decline_plan_item(&ids[0], None, None),
    ] {
        let mut misspelled = command.clone();
        misspelled["expected_fee"] = json!(1);
        let reply = post_command(&office, &cookie, &office.chart_id, "typo", &misspelled).await;
        assert!(reply.status.is_client_error(), "{misspelled}");
        assert_ne!(reply.status, StatusCode::CONFLICT, "{misspelled}");
        assert_eq!(
            item_statuses(&office, &cookie, &ids).await,
            ["proposed", "proposed", "proposed"]
        );
    }
}

#[tokio::test]
async fn a_plan_item_of_another_chart_is_refused_as_a_chart_mismatch_and_writes_nothing() {
    let (office, cookie, item) = planned_office().await;
    let other = office
        .store
        .call(|db| open_chart(db, "other-person", "Grace").0)
        .await
        .unwrap();
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    for (key, command) in [
        ("accept", accept_plan_item(&item)),
        ("decline", decline_plan_item(&item, None, None)),
    ] {
        let reply = post_command(&office, &cookie, &other, key, &command).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(reply.json()["error"], "chart_mismatch", "{key}");
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
}

#[tokio::test]
async fn deciding_a_plan_item_without_plan_write_is_forbidden_and_audited_naming_the_permission() {
    let (office, _, item) = planned_office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    for (key, action, command) in [
        ("accept", "accept_plan_item", accept_plan_item(&item)),
        (
            "decline",
            "decline_plan_item",
            decline_plan_item(&item, None, None),
        ),
    ] {
        let reply = post_command(&office, &hygienist, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{key}");
        let denied = audits(&office.store, HYGIENIST, action).await;
        assert_eq!(denied.len(), 1, "{key}");
        assert_eq!(denied[0].0, "denied");
        assert_eq!(denied[0].1.as_deref(), Some("plan.write"));
    }
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
}

async fn insert_primary_coverage(office: &Office) {
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
                (CHARGE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                 VALUES (?1, 'fx-root-canal', '2020-01-01', 10000)",
                [CHARGE_SCHEDULE],
            );
            execute!(
                db,
                "UPDATE practice SET default_fee_schedule_id = ?1",
                [CHARGE_SCHEDULE],
            );
            execute!(
                db,
                "INSERT INTO carrier (id, practice_id, name) VALUES ('carrier', ?1, 'Delta')",
                [PRACTICE],
            );
            execute!(
                db,
                "INSERT INTO insurance_plan \
                 (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
                  coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
                 VALUES ('plan', ?1, 'carrier', 'PPO', 'amount', 1000, 'percent', 80, 'unlimited', NULL)",
                [PRACTICE],
            );
        })
        .await
        .unwrap();
    let chart_id = office.chart_id.clone();
    office
        .store
        .call(move |db| {
            let subscriber = patients::create_person(
                db,
                &CommandRequest {
                    user_id: CLINICIAN,
                    idempotency_key: "subscriber",
                    request_hash: "subscriber",
                },
                &NewPerson {
                    first_name: "Sam",
                    last_name: "Lovelace",
                    birth_date: None,
                    mobile_phone: None,
                    email: None,
                },
            )
            .unwrap();
            execute!(
                db,
                "INSERT INTO coverage \
                 (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
                  ordinal, effective_from) \
                 VALUES ('coverage', ?1, 'plan', ?2, 'self', 'primary', '2020-01-01')",
                (chart_id, subscriber),
            );
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn the_summary_estimate_is_sent_only_to_readers_with_patient_view() {
    let (office, cookie, item) = planned_office().await;
    insert_primary_coverage(&office).await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let chart_only = self::cookie(&office.app, CHART_ONLY).await;
    let full = summary_item(&office, &cookie, &item).await;
    assert_eq!(full["fee_cents"], 10_000);
    assert_eq!(
        full["estimate"],
        json!({ "writeoff_cents": 0, "insurer_cents": 7_200, "patient_cents": 2_800 })
    );
    let limited = summary_item(&office, &chart_only, &item).await;
    assert_eq!(limited["fee_cents"], 10_000);
    assert_eq!(limited["estimate"], Value::Null);
    assert_eq!(
        limited["allowed_actions"],
        json!(["accept", "decline", "refer"])
    );
}

const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2026. The payer's EOB decides.";

#[test]
fn the_basis_kind_serializes_as_estimate_from_eob_or_unknown() {
    assert_eq!(
        serde_json::to_value(BasisKindPayload::Estimate).unwrap(),
        json!("estimate")
    );
    assert_eq!(
        serde_json::to_value(BasisKindPayload::FromEob).unwrap(),
        json!("from_eob")
    );
    assert_eq!(
        serde_json::to_value(BasisKindPayload::Unknown).unwrap(),
        json!("unknown")
    );
    assert_eq!(
        serde_json::to_value(BasisPayload {
            kind: BasisKindPayload::FromEob,
            note: "The payer stated 8000 cents.".to_string(),
        })
        .unwrap(),
        json!({ "kind": "from_eob", "note": "The payer stated 8000 cents." })
    );
}

#[test]
fn a_from_eob_basis_converts_to_the_from_eob_kind_with_its_carrier_note() {
    let payload = BasisPayload::from(prakari::coverage::Basis::FromEob {
        carrier: "Aetna".to_string(),
        second_payer_open: true,
        line_open: false,
    });
    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({ "kind": "from_eob", "note": "From the Aetna EOB; a second payer is still open." })
    );
}

#[tokio::test]
async fn the_chart_summary_payload_carries_estimate_basis_and_omits_it_without_patient_view() {
    let (office, cookie, item) = planned_office().await;
    insert_primary_coverage(&office).await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let chart_only = self::cookie(&office.app, CHART_ONLY).await;
    let full = summary_item(&office, &cookie, &item).await;
    assert_eq!(full["fee_cents"], 10_000);
    assert_eq!(
        full["estimate"],
        json!({ "writeoff_cents": 0, "insurer_cents": 7_200, "patient_cents": 2_800 })
    );
    assert_eq!(
        full["estimate_basis"],
        json!({ "kind": "estimate", "note": ESTIMATE_NOTE })
    );
    assert_ne!(full["estimate"]["patient_cents"], full["fee_cents"]);
    let limited = summary_item(&office, &chart_only, &item).await;
    assert_eq!(limited["fee_cents"], 10_000);
    assert_eq!(limited["estimate"], Value::Null);
    assert_eq!(limited["estimate_basis"], Value::Null);
}

#[tokio::test]
async fn a_decision_made_through_chart_commands_stores_the_estimate_on_the_decision_row() {
    let (office, cookie, item) = planned_office().await;
    insert_primary_coverage(&office).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "accept",
        &accept_plan_item(&item),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let stored = text(
        &office.store,
        "SELECT estimate.insurer_cents || '/' || estimate.patient_cents \
         FROM treatment_plan_item_acceptance decision \
         JOIN estimate ON estimate.id = decision.estimate_id \
         WHERE decision.plan_item_id = ?1",
        &item,
    )
    .await;
    assert_eq!(stored, "7200/2800");
}

#[tokio::test]
async fn deciding_a_completed_plan_item_is_refused_with_a_staff_sentence_and_offers_no_action() {
    let (office, cookie, item) = planned_office().await;
    let mut completion = completed(
        "complete_procedure",
        &office.chart_id,
        "fx-root-canal",
        "18",
    );
    completion["input"]["plan_item_id"] = json!(item);
    let done = post_command(&office, &cookie, &office.chart_id, "complete", &completion).await;
    assert_eq!(
        done.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&done.body)
    );
    for (key, command) in [
        ("accept", accept_plan_item(&item)),
        ("decline", decline_plan_item(&item, None, None)),
    ] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(reply.json()["error"], "plan_item_already_completed");
        assert_eq!(
            reply.json()["message"],
            "That plan item is already completed."
        );
    }
    assert_eq!(
        summary_item(&office, &cookie, &item).await["allowed_actions"],
        json!([])
    );
}

#[tokio::test]
async fn referring_one_plan_item_marks_only_that_item_and_clearing_it_unmarks_it() {
    let (office, cookie, ids) = plan_three_items().await;
    let marked = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "refer",
        &set_plan_item_referred(&ids[1], true),
    )
    .await;
    assert_eq!(marked.status, StatusCode::OK);
    assert_eq!(marked.json()["undoable"], false);
    assert_eq!(
        text(
            &office.store,
            "SELECT procedure_code_id FROM treatment_plan_item WHERE id = ?1",
            &ids[1],
        )
        .await,
        "fx-bridge-retainer"
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &ids[1],
        )
        .await,
        "1"
    );
    assert_eq!(
        summary_item(&office, &cookie, &ids[1]).await["allowed_actions"],
        json!(["accept", "decline", "unrefer"])
    );
    assert_eq!(
        summary_item(&office, &cookie, &ids[1]).await["status"],
        "proposed"
    );
    for id in [&ids[0], &ids[2]] {
        assert_eq!(
            text(
                &office.store,
                "SELECT procedure_code_id FROM treatment_plan_item WHERE id = ?1",
                id,
            )
            .await,
            "fx-root-canal",
            "{id}"
        );
        assert_eq!(
            text(
                &office.store,
                "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
                id,
            )
            .await,
            "0",
            "{id}"
        );
        assert_eq!(
            summary_item(&office, &cookie, id).await["allowed_actions"],
            json!(["accept", "decline", "refer"]),
            "{id}"
        );
        assert_eq!(
            summary_item(&office, &cookie, id).await["status"],
            "proposed",
            "{id}"
        );
    }
    let cleared = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "unrefer",
        &set_plan_item_referred(&ids[1], false),
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK);
    assert_eq!(cleared.json()["undoable"], false);
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &ids[1],
        )
        .await,
        "0"
    );
    assert_eq!(
        summary_item(&office, &cookie, &ids[1]).await["allowed_actions"],
        json!(["accept", "decline", "refer"])
    );
    assert_eq!(
        summary_item(&office, &cookie, &ids[1]).await["status"],
        "proposed"
    );
    for id in [&ids[0], &ids[2]] {
        assert_eq!(
            text(
                &office.store,
                "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
                id,
            )
            .await,
            "0",
            "{id}"
        );
        assert_eq!(
            summary_item(&office, &cookie, id).await["allowed_actions"],
            json!(["accept", "decline", "refer"]),
            "{id}"
        );
    }
}

#[tokio::test]
async fn referring_a_completed_plan_item_is_refused_with_the_completed_sentence_and_offers_no_action()
 {
    let (office, cookie, item) = planned_office().await;
    let mut completion = completed(
        "complete_procedure",
        &office.chart_id,
        "fx-root-canal",
        "18",
    );
    completion["input"]["plan_item_id"] = json!(item);
    let done = post_command(&office, &cookie, &office.chart_id, "complete", &completion).await;
    assert_eq!(
        done.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&done.body)
    );
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "refer",
        &set_plan_item_referred(&item, true),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "plan_item_already_completed");
    assert_eq!(
        reply.json()["message"],
        "That plan item is already completed."
    );
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &item,
        )
        .await,
        "0"
    );
    assert_eq!(
        summary_item(&office, &cookie, &item).await["allowed_actions"],
        json!([])
    );
}

#[tokio::test]
async fn referring_a_plan_item_of_another_chart_is_a_chart_mismatch_and_writes_nothing() {
    let (office, cookie, item) = planned_office().await;
    let other = another_chart(&office).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "refer",
        &set_plan_item_referred(&item, true),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &item,
        )
        .await,
        "0"
    );
}

#[tokio::test]
async fn referring_an_unknown_plan_item_is_not_found_and_writes_nothing() {
    let (office, cookie, item) = planned_office().await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "missing",
        &set_plan_item_referred("01JA0000000000000000000999", true),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
    assert_eq!(reply.json()["message"], Value::Null);
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &item,
        )
        .await,
        "0"
    );
}

#[tokio::test]
async fn referring_a_plan_item_without_plan_write_is_forbidden_and_audited_naming_the_permission() {
    let (office, _, item) = planned_office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let events = count(&office.store, "SELECT COUNT(*) FROM chart_event").await;
    let reply = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "refer",
        &set_plan_item_referred(&item, true),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let denied = audits(&office.store, HYGIENIST, "set_plan_item_referred").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("plan.write"));
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM chart_event").await,
        events
    );
    assert_eq!(
        text(
            &office.store,
            "SELECT CAST(referred AS TEXT) FROM treatment_plan_item WHERE id = ?1",
            &item,
        )
        .await,
        "0"
    );
}

fn perio_entry_on(tooth: u8, sites: &[&str], extra: Value) -> Value {
    let mut entry = json!({
        "teeth": { "first": tooth, "last": tooth },
        "sites": sites,
        "depth_mm": null,
        "bleeding": null,
    });
    for (key, value) in extra.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry
}

fn stage_command(exam_id: &str, stage: u8, grade: &str) -> Value {
    json!({ "command": "stage_perio_exam", "exam_id": exam_id, "stage": stage, "grade": grade })
}

async fn record_exam_for_staging(office: &Office, cookie: &str) -> String {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        "stage-exam",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

fn assert_refusal(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{code}");
    assert_eq!(reply.json()["error"], code);
    assert_eq!(reply.json()["message"], message);
}

#[tokio::test]
async fn every_perio_refusal_returns_its_code_and_staff_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let readings = |entry: Value| perio_readings_with(&chart, entry);
    let stateless = [
        (
            "no_entries",
            json!({
                "command": "record_perio_readings",
                "input": { "chart_id": chart, "exam_on": SERVICE_DAY, "entries": [] }
            }),
            "Enter at least one reading.",
        ),
        (
            "no_sites",
            readings(perio_entry_on(9, &[], json!({ "depth_mm": 3 }))),
            "Choose at least one site for the reading.",
        ),
        (
            "nothing_to_set",
            readings(perio_entry_on(9, &["B"], json!({}))),
            "Enter a depth, bleeding, suppuration, recession, mobility, furcation or mucogingival reading.",
        ),
        (
            "invalid_tooth_range",
            readings(perio_entry_on(
                9,
                &["B"],
                json!({ "teeth": { "first": 0, "last": 9 }, "depth_mm": 3 }),
            )),
            "Choose a tooth range from 1 to 32, with the first tooth before the last.",
        ),
        (
            "depth_out_of_range",
            readings(perio_entry_on(9, &["B"], json!({ "depth_mm": 16 }))),
            "Enter a pocket depth from 0 to 15 mm.",
        ),
        (
            "perio_under_with_depth",
            readings(perio_entry_on(
                9,
                &["B"],
                json!({ "depth_mm": 3, "under_threshold": true }),
            )),
            "Give a depth or under, not both.",
        ),
        (
            "recession_out_of_range",
            readings(perio_entry_on(9, &["B"], json!({ "recession_mm": 16 }))),
            "Enter recession from -15 to 15 mm.",
        ),
        (
            "mobility_out_of_range",
            readings(perio_entry_on(9, &[], json!({ "mobility": 4 }))),
            "Enter mobility from 0 to 3.",
        ),
        (
            "furcation_out_of_range",
            readings(perio_entry_on(3, &["B"], json!({ "furcation": 4 }))),
            "Enter furcation from 0 to 3.",
        ),
        (
            "perio_furcation_site",
            readings(perio_entry_on(8, &["B"], json!({ "furcation": 1 }))),
            "Tooth 8 has no furcation.",
        ),
        (
            "perio_band_part",
            readings(perio_entry_on(
                9,
                &["DB", "B", "MB"],
                json!({ "mobility": 2, "fill_empty_only": true }),
            )),
            "A band fills depth, bleeding, suppuration and recession only.",
        ),
        (
            "stage_out_of_range",
            stage_command(&exam_id, 5, "B"),
            "Choose a stage from I to IV.",
        ),
        (
            "bone_loss_out_of_range",
            bone_loss_command(&exam_id, 101),
            "Bone loss is a whole percentage from 0 to 100.",
        ),
    ];
    for (code, command, message) in stateless {
        let reply = post_command(&office, &cookie, &chart, code, &command).await;
        assert_refusal(&reply, code, message);
    }

    let filled = post_command(
        &office,
        &cookie,
        &chart,
        "fill-band",
        &readings(perio_entry_on(
            9,
            &["DB", "B", "MB"],
            json!({ "depth_mm": 4 }),
        )),
    )
    .await;
    assert_eq!(filled.status, StatusCode::OK);
    let again = post_command(
        &office,
        &cookie,
        &chart,
        "fill-band-again",
        &readings(perio_entry_on(
            9,
            &["DB", "B", "MB"],
            json!({ "depth_mm": 5, "fill_empty_only": true }),
        )),
    )
    .await;
    assert_refusal(
        &again,
        "perio_band_filled",
        "#9 buccal sites already have readings; name a site to change one",
    );

    let missing = post_command(
        &office,
        &cookie,
        &chart,
        "missing",
        &finding(&chart, "missing", "20", None),
    )
    .await;
    assert_eq!(missing.status, StatusCode::OK);
    let on_missing = post_command(
        &office,
        &cookie,
        &chart,
        "on-missing",
        &readings(perio_entry_on(20, &["B"], json!({ "depth_mm": 3 }))),
    )
    .await;
    assert_refusal(
        &on_missing,
        "tooth_missing",
        "That tooth is shown missing. Choose a tooth that is present.",
    );
}

#[tokio::test]
async fn staging_an_exam_entered_in_error_is_refused_with_its_sentence_and_stages_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let withdrawn = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "withdraw",
        &json!({ "command": "enter_in_error", "stream": { "perio_exam": exam_id }, "reason": "wrong chart" }),
    )
    .await;
    assert_eq!(withdrawn.status, StatusCode::OK);
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "stage",
        &stage_command(&exam_id, 3, "B"),
    )
    .await;
    assert_refusal(
        &reply,
        "entry_entered_in_error",
        "That entry has already been marked as entered in error.",
    );
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_exam WHERE stage IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn staging_an_exam_stores_the_stage_and_grade_on_that_exam_and_the_read_shows_them() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "stage",
        &stage_command(&exam_id, 3, "C"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let exam = send(&office.app, get(&perio_path(&office.chart_id), &cookie)).await;
    assert_eq!(exam.json()["stage"], 3);
    assert_eq!(exam.json()["grade"], "C");
}

#[tokio::test]
async fn staging_an_unknown_exam_is_not_found_so_the_id_does_not_leak() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "stage",
        &stage_command(UNKNOWN_CHART, 2, "A"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn staging_another_charts_exam_conflicts_and_stages_nothing() {
    let office = office().await;
    let other = another_chart(&office).await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let reply = post_command(
        &office,
        &cookie,
        &other,
        "stage",
        &stage_command(&exam_id, 2, "A"),
    )
    .await;
    assert_chart_mismatch(&reply);
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_exam WHERE stage IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn the_exam_read_and_the_summary_carry_mobility_furcation_stage_and_grade() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let recorded = post_command(
        &office,
        &cookie,
        &chart,
        "record",
        &json!({
            "command": "record_perio_readings",
            "input": {
                "chart_id": chart,
                "exam_on": SERVICE_DAY,
                "entries": [
                    perio_entry_on(3, &["B"], json!({ "depth_mm": 4, "furcation": 2 })),
                    perio_entry_on(30, &[], json!({ "mobility": 3 })),
                    perio_entry_on(8, &[], json!({ "mobility": 1 })),
                    perio_entry_on(5, &[], json!({ "mobility": 3 })),
                ],
            }
        }),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let exam_id = command_result(
        &office.store,
        recorded.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let staged = post_command(
        &office,
        &cookie,
        &chart,
        "stage",
        &stage_command(&exam_id, 4, "C"),
    )
    .await;
    assert_eq!(staged.status, StatusCode::OK);

    let exam = send(&office.app, get(&perio_path(&chart), &cookie))
        .await
        .json();
    assert_eq!(exam["stage"], 4);
    assert_eq!(exam["grade"], "C");
    assert_eq!(
        exam["teeth"],
        json!([
            { "tooth": 5, "mobility": 3 },
            { "tooth": 8, "mobility": 1 },
            { "tooth": 30, "mobility": 3 }
        ])
    );
    assert_eq!(exam["sites"][0]["furcation"], 2);

    let summary = send(&office.app, get(&summary_path(&chart), &cookie))
        .await
        .json();
    let shown = &summary["perio_exams"][0];
    assert_eq!(shown["worst_mobility"], 3);
    assert_eq!(shown["mobility_teeth"], json!([5, 30]));
    assert_eq!(shown["worst_furcation"], 2);
    assert_eq!(
        shown["furcation_sites"],
        json!([{ "tooth": 3, "site": "B" }])
    );
    assert_eq!(shown["stage"], 4);
    assert_eq!(shown["grade"], "C");
}

#[tokio::test]
async fn each_grade_is_stored_and_shown_as_its_own_letter() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let chart = office.chart_id.clone();
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    for (stage, grade) in [(1, "A"), (2, "B"), (4, "C")] {
        let staged = post_command(
            &office,
            &cookie,
            &chart,
            &format!("stage-{grade}"),
            &stage_command(&exam_id, stage, grade),
        )
        .await;
        assert_eq!(staged.status, StatusCode::OK, "{grade}");
        let exam = send(&office.app, get(&perio_path(&chart), &cookie))
            .await
            .json();
        assert_eq!(exam["stage"], stage, "{grade}");
        assert_eq!(exam["grade"], grade, "{grade}");
        let summary = send(&office.app, get(&summary_path(&chart), &cookie))
            .await
            .json();
        assert_eq!(summary["perio_exams"][0]["stage"], stage, "{grade}");
        assert_eq!(summary["perio_exams"][0]["grade"], grade, "{grade}");
    }
}

fn revise_command(exam_id: &str, depth_mm: u8, reason: &str) -> Value {
    json!({
        "command": "revise_perio_exam",
        "exam_id": exam_id,
        "entries": [perio_entry_on(12, &["B"], json!({ "depth_mm": depth_mm }))],
        "reason": reason,
    })
}

async fn perio_depth(office: &Office, cookie: &str, tooth: u64, site: &str) -> Value {
    let exam = send(&office.app, get(&perio_path(&office.chart_id), cookie))
        .await
        .json();
    exam["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reading| reading["tooth"] == tooth && reading["site"] == site)
        .unwrap()["depth_mm"]
        .clone()
}

#[tokio::test]
async fn revising_a_perio_depth_with_a_reason_replaces_the_depth_and_audits_the_revision() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    assert_eq!(perio_depth(&office, &cookie, 12, "B").await, 3);
    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise-depth",
        &revise_command(&exam_id, 6, "Probe slipped"),
    )
    .await;
    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
    assert_eq!(perio_depth(&office, &cookie, 12, "B").await, 6);
    let audited = audits(&office.store, CLINICIAN, "revise_perio_exam").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].0, "success");
}

#[tokio::test]
async fn revising_a_perio_depth_without_a_reason_is_refused_and_keeps_the_depth() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise-no-reason",
        &revise_command(&exam_id, 6, "  "),
    )
    .await;
    assert_refusal(&reply, "reason_required", "Enter a reason for this change.");
    assert_eq!(perio_depth(&office, &cookie, 12, "B").await, 3);
}

#[tokio::test]
async fn revising_another_users_perio_depth_without_correct_any_is_forbidden_and_keeps_the_depth() {
    let office = office().await;
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
    let clinician = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &clinician).await;
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let reply = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "revise-other",
        &revise_command(&exam_id, 6, "Probe slipped"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    let denied = audits(&office.store, HYGIENIST, "revise_perio_exam").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].0, "denied");
    assert_eq!(denied[0].1.as_deref(), Some("chart.correct_any"));
    assert_eq!(perio_depth(&office, &clinician, 12, "B").await, 3);
}

const DISJOINT_USER: &str = "01JA0000000000000000000016";
const DISJOINT_ROLE: &str = "01JA00000000000000000000A5";

#[tokio::test]
async fn two_signed_in_users_posting_different_perio_sites_both_succeed_and_the_exam_read_holds_both()
 {
    let office = office().await;
    add_hygienist(&office).await;
    office
        .store
        .call(|db| {
            grant(
                db,
                DISJOINT_USER,
                "Dentist",
                DISJOINT_ROLE,
                "chart.record",
                None,
            );
            execute!(
                db,
                "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'chart.correct_own')",
                [DISJOINT_ROLE],
            );
        })
        .await
        .unwrap();
    let held: Vec<String> = office
        .store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT permission FROM role_permission WHERE role_id = ?1 ORDER BY permission",
                )
                .unwrap()
                .query_map([DISJOINT_ROLE], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        held,
        vec!["chart.correct_own".to_string(), "chart.record".to_string()]
    );
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let dentist = cookie(&office.app, DISJOINT_USER).await;
    let mesial = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "mesial",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 4 })),
        ),
    )
    .await;
    assert_eq!(mesial.status, StatusCode::OK, "{}", mesial.json());
    let buccal = post_command(
        &office,
        &dentist,
        &office.chart_id,
        "buccal",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(3, &["B"], json!({ "depth_mm": 5 })),
        ),
    )
    .await;
    assert_eq!(buccal.status, StatusCode::OK, "{}", buccal.json());
    assert_eq!(
        count(&office.store, "SELECT COUNT(*) FROM perio_exam").await,
        1
    );
    let exam = read_exam(&office, &hygienist).await;
    assert_eq!(exam["exam_on"], SERVICE_DAY);
    assert_eq!(exam["sites"].as_array().unwrap().len(), 2);
    assert_eq!(site_of(&exam, 3, "MB")["depth_mm"], 4);
    assert_eq!(site_of(&exam, 3, "B")["depth_mm"], 5);
}

async fn record_exam_with_command(office: &Office, cookie: &str, key: &str) -> (String, String) {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let command_id = reply.json()["command_id"].as_str().unwrap().to_string();
    let exam_id = command_result(&office.store, &command_id).await;
    (command_id, exam_id)
}

async fn read_exam(office: &Office, cookie: &str) -> Value {
    send(&office.app, get(&perio_path(&office.chart_id), cookie))
        .await
        .json()
}

fn site_of(exam: &Value, tooth: u64, site: &str) -> Value {
    exam["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reading| reading["tooth"] == tooth && reading["site"] == site)
        .unwrap()
        .clone()
}

async fn replay_exam(office: &Office, cookie: &str, exam_id: &str) -> Value {
    send(
        &office.app,
        get(
            &format!("{}/exams/{exam_id}", perio_path(&office.chart_id)),
            cookie,
        ),
    )
    .await
    .json()
}

const REPORT_FIELDS: [&str; 5] = [
    "bleeding_sites",
    "bleeding_pct_tenths",
    "coverage",
    "sites_carried",
    "recorded_by",
];

#[tokio::test]
async fn the_exam_read_carries_bleeding_coverage_and_both_recorders_in_order_and_replay_agrees() {
    let office = office().await;
    add_hygienist(&office).await;
    let clinician = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = record_exam_with_command(&office, &clinician, "depths").await;
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let bleeding = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "bop",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(13, &["B"], json!({ "depth_mm": 2, "bleeding": true })),
        ),
    )
    .await;
    assert_eq!(bleeding.status, StatusCode::OK, "{}", bleeding.json());

    let exam = read_exam(&office, &clinician).await;
    let replayed = replay_exam(&office, &clinician, &exam_id).await;

    assert_eq!(exam["bleeding_sites"], 1);
    assert_eq!(exam["bleeding_pct_tenths"], 500);
    assert_eq!(exam["coverage"], "partial");
    assert_eq!(exam["sites_carried"], 0);
    assert_eq!(exam["recorded_by"], json!(["Dr. Grace", "Hygienist"]));
    for field in REPORT_FIELDS {
        assert_eq!(replayed[field], exam[field], "{field}");
    }
}

#[tokio::test]
async fn a_carried_exam_read_counts_its_carried_sites_and_names_no_recorder_or_bleeding_rate() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, _, exam_id) = carried_exam(&office, &cookie).await;

    let exam = read_exam(&office, &cookie).await;
    let replayed = replay_exam(&office, &cookie, &exam_id).await;

    assert_eq!(exam["sites_carried"], 2);
    assert_eq!(exam["recorded_by"], json!([]));
    assert_eq!(exam["sites_assessed"], 0);
    assert_eq!(exam["bleeding_sites"], 0);
    assert_eq!(exam["bleeding_pct_tenths"], Value::Null);
    assert_eq!(exam["coverage"], "partial");
    for field in REPORT_FIELDS {
        assert_eq!(replayed[field], exam[field], "{field}");
    }
}

async fn add_hygienist(office: &Office) {
    office
        .store
        .call(|db| {
            execute!(
                db,
                "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                [HYGIENIST],
            );
            assign(db, HYGIENIST, "hyg");
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_perio_site_its_author_recorded_today_is_undoable_with_the_recording_command() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (command_id, _) = record_exam_with_command(&office, &cookie, "own-recording").await;
    let exam = read_exam(&office, &cookie).await;
    let site = site_of(&exam, 12, "B");
    assert_eq!(site["undoable_by_reader"], true);
    assert_eq!(site["undo_command_id"], command_id);
    assert_eq!(site["undo_refusal"], Value::Null);
    assert_eq!(
        exam["allowed_actions"],
        json!([
            "readings_added",
            "revised",
            "readings_undone",
            "entered_in_error",
            "recording_undone",
            "staged",
            "finished",
            "bone_loss_recorded",
            "surface_recession_recorded"
        ])
    );
    assert_eq!(exam["enter_in_error_refusal"], Value::Null);
    assert_eq!(exam["finish_refusal"], Value::Null);
    assert_eq!(exam["finished_at"], Value::Null);
    let listed = listed_exams(&office, &cookie).await;
    assert_eq!(exam["sites_assessed"], 1);
    assert_eq!(exam["sites_eligible"], listed[0]["sites_eligible"]);
}

#[tokio::test]
async fn a_staged_exam_refuses_undo_of_its_recording_and_says_so_on_the_site() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (command_id, exam_id) =
        record_exam_with_command(&office, &cookie, "staged-recording").await;
    let staged = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "stage",
        &stage_command(&exam_id, 2, "B"),
    )
    .await;
    assert_eq!(staged.status, StatusCode::OK);
    let site = site_of(&read_exam(&office, &cookie).await, 12, "B");
    assert_eq!(site["undoable_by_reader"], false);
    assert_eq!(site["undo_command_id"], Value::Null);
    assert_eq!(
        site["undo_refusal"],
        "This exam has been staged, so its readings can't be undone. Revise the value with a reason."
    );
    let undone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo-staged",
        &json!({ "command": "undo", "undone_command_id": command_id, "reason": "Wrong entry" }),
    )
    .await;
    assert_refusal(
        &undone,
        "stream_changed_after_command",
        "That entry was changed after it was recorded, so it cannot be undone. Correct it or mark it entered in error instead.",
    );
}

#[tokio::test]
async fn another_users_perio_site_on_a_staged_exam_names_the_reader_refusal_not_the_stage() {
    let office = office().await;
    add_hygienist(&office).await;
    let clinician = cookie(&office.app, CLINICIAN).await;
    let (command_id, exam_id) =
        record_exam_with_command(&office, &clinician, "other-recording").await;
    let staged = post_command(
        &office,
        &clinician,
        &office.chart_id,
        "stage",
        &stage_command(&exam_id, 3, "A"),
    )
    .await;
    assert_eq!(staged.status, StatusCode::OK);
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let site = site_of(&read_exam(&office, &hygienist).await, 12, "B");
    assert_eq!(site["undoable_by_reader"], false);
    assert_eq!(site["undo_command_id"], Value::Null);
    assert_eq!(
        site["undo_refusal"],
        "Only the person who entered this, on the same day, or someone who may correct any entry can undo it."
    );
    let undone = post_command(
        &office,
        &hygienist,
        &office.chart_id,
        "undo-other-staged",
        &json!({ "command": "undo", "undone_command_id": command_id, "reason": "Wrong entry" }),
    )
    .await;
    assert_eq!(undone.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_exam_entered_in_error_offers_no_further_actions_and_says_why() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = record_exam_with_command(&office, &cookie, "error-recording").await;
    let marked = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mark-error",
        &json!({ "command": "enter_in_error", "stream": { "perio_exam": exam_id }, "reason": "Wrong patient" }),
    )
    .await;
    assert_eq!(marked.status, StatusCode::OK, "{}", marked.json());
    let shown = send(
        &office.app,
        get(
            &format!("{}/exams/{exam_id}", perio_path(&office.chart_id)),
            &cookie,
        ),
    )
    .await
    .json();
    assert_eq!(shown["status"], "entered_in_error");
    assert_eq!(shown["allowed_actions"], json!([]));
    assert_eq!(
        shown["enter_in_error_refusal"],
        "That exam has already been marked as entered in error."
    );
}

#[tokio::test]
async fn a_site_whose_value_came_from_a_revision_says_it_was_revised_and_cannot_be_undone() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = record_exam_with_command(&office, &cookie, "revised-recording").await;
    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise-value",
        &revise_command(&exam_id, 6, "Probe slipped"),
    )
    .await;
    assert_eq!(revised.status, StatusCode::OK);
    let site = site_of(&read_exam(&office, &cookie).await, 12, "B");
    assert_eq!(site["undoable_by_reader"], false);
    assert_eq!(site["undo_command_id"], Value::Null);
    assert_eq!(
        site["undo_refusal"],
        "This value was revised. Revise it again with a reason, or mark the exam entered in error."
    );
}

#[tokio::test]
async fn a_reader_with_correct_any_sees_another_users_perio_site_as_undoable_and_the_undo_succeeds()
{
    let office = office().await;
    add_hygienist(&office).await;
    let hygienist = cookie(&office.app, HYGIENIST).await;
    let (command_id, _) = record_exam_with_command(&office, &hygienist, "hyg-recording").await;
    let clinician = cookie(&office.app, CLINICIAN).await;
    let site = site_of(&read_exam(&office, &clinician).await, 12, "B");
    assert_eq!(site["undoable_by_reader"], true);
    assert_eq!(site["undo_command_id"], command_id);
    assert_eq!(site["undo_refusal"], Value::Null);
    let undone = post_command(
        &office,
        &clinician,
        &office.chart_id,
        "undo-others",
        &json!({ "command": "undo", "undone_command_id": command_id, "reason": "Wrong entry" }),
    )
    .await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.json());
}

#[tokio::test]
async fn a_recording_blocked_by_a_later_readings_batch_says_a_later_entry_still_stands() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, _) = record_exam_with_command(&office, &cookie, "blocked-recording").await;
    let later = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "later-readings",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["L"], json!({ "depth_mm": 5 })),
        ),
    )
    .await;
    assert_eq!(later.status, StatusCode::OK);
    let site = site_of(&read_exam(&office, &cookie).await, 12, "B");
    assert_eq!(site["undoable_by_reader"], false);
    assert_eq!(site["undo_command_id"], Value::Null);
    assert_eq!(
        site["undo_refusal"],
        "A later entry on this exam still stands, so this recording can't be undone. Undo that entry first, or mark the exam entered in error."
    );
}

fn finish_command(exam_id: &str, acknowledge_incomplete: bool) -> Value {
    json!({
        "command": "finish_perio_exam",
        "exam_id": exam_id,
        "acknowledge_incomplete": acknowledge_incomplete,
    })
}

async fn record_whole_mouth_exam(office: &Office, cookie: &str, key: &str) -> String {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &json!({
            "command": "record_perio_readings",
            "input": {
                "chart_id": office.chart_id,
                "exam_on": SERVICE_DAY,
                "entries": [{
                    "teeth": { "first": 1, "last": 32 },
                    "sites": ["DB", "B", "MB", "DL", "L", "ML"],
                    "depth_mm": 3,
                    "bleeding": null,
                    "fill_empty_only": true,
                }]
            }
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

async fn finished_exam_of_one_site(office: &Office, cookie: &str) -> (String, String) {
    let (command_id, exam_id) = record_exam_with_command(office, cookie, "finish-recording").await;
    let finished = post_command(
        office,
        cookie,
        &office.chart_id,
        "finish",
        &finish_command(&exam_id, true),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());
    (command_id, exam_id)
}

async fn listed_exams(office: &Office, cookie: &str) -> Value {
    send(
        &office.app,
        get(
            &format!("{}/exams?on={SERVICE_DAY}", perio_path(&office.chart_id)),
            cookie,
        ),
    )
    .await
    .json()
}

#[tokio::test]
async fn an_incomplete_exam_is_refused_with_its_unassessed_count_until_the_acknowledgement_is_sent()
{
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = record_exam_with_command(&office, &cookie, "incomplete-recording").await;
    let listed = listed_exams(&office, &cookie).await;
    let eligible = listed[0]["sites_eligible"].as_u64().unwrap();
    assert_eq!(listed[0]["sites_assessed"], 1);

    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish-bare",
        &finish_command(&exam_id, false),
    )
    .await;

    assert_refusal(
        &refused,
        "perio_exam_incomplete",
        &format!(
            "{} of {eligible} eligible sites are not assessed.",
            eligible - 1
        ),
    );
    assert_eq!(read_exam(&office, &cookie).await["status"], "recorded");
}

#[tokio::test]
async fn finishing_an_exam_with_the_acknowledgement_marks_it_finished_and_states_the_finish_refusal()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    finished_exam_of_one_site(&office, &cookie).await;

    let exam = read_exam(&office, &cookie).await;

    assert_eq!(exam["status"], "finished");
    assert!(exam["finished_at"].is_string());
    assert_eq!(exam["sites_assessed"], 1);
    assert_eq!(
        exam["sites_eligible"],
        listed_exams(&office, &cookie).await[0]["sites_eligible"]
    );
    assert_eq!(
        exam["allowed_actions"],
        json!([
            "revised",
            "entered_in_error",
            "staged",
            "bone_loss_recorded"
        ])
    );
    assert_eq!(exam["finish_refusal"], "This exam is already finished.");
    assert_eq!(exam["enter_in_error_refusal"], Value::Null);
    let audited = audits(&office.store, CLINICIAN, "finish_perio_exam").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].0, "success");
}

#[tokio::test]
async fn a_whole_mouth_exam_finishes_without_the_acknowledgement() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_whole_mouth_exam(&office, &cookie, "whole-mouth").await;

    let finished = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish-whole",
        &finish_command(&exam_id, false),
    )
    .await;

    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());
    assert_eq!(read_exam(&office, &cookie).await["status"], "finished");
}

#[tokio::test]
async fn finishing_twice_is_refused_as_already_finished() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = finished_exam_of_one_site(&office, &cookie).await;

    let again = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish-again",
        &finish_command(&exam_id, true),
    )
    .await;

    assert_refusal(
        &again,
        "perio_exam_already_finished",
        "This exam is already finished.",
    );
}

#[tokio::test]
async fn every_site_of_a_finished_exam_says_the_exam_is_finished_instead_of_offering_undo() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (command_id, exam_id) =
        record_exam_with_command(&office, &cookie, "finish-sites-recording").await;
    let later = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish-sites-later",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["L"], json!({ "depth_mm": 5 })),
        ),
    )
    .await;
    assert_eq!(later.status, StatusCode::OK);
    let finished = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish-sites",
        &finish_command(&exam_id, true),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK);
    let exam = read_exam(&office, &cookie).await;

    for site_name in ["B", "L"] {
        let site = site_of(&exam, 12, site_name);
        assert_eq!(site["undoable_by_reader"], false, "{site_name}");
        assert_eq!(site["undo_command_id"], Value::Null, "{site_name}");
        assert_eq!(
            site["undo_refusal"], "This exam is finished. Revise it with a reason.",
            "{site_name}"
        );
    }
    let undone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo-finished",
        &json!({ "command": "undo", "undone_command_id": command_id, "reason": "Wrong entry" }),
    )
    .await;
    assert_refusal(
        &undone,
        "perio_exam_finished",
        "This exam is finished. Revise it with a reason.",
    );
}

#[tokio::test]
async fn readings_for_a_finished_exam_are_refused_by_id_and_by_date_with_the_same_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = finished_exam_of_one_site(&office, &cookie).await;

    let by_id = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "late-by-id",
        &json!({
            "command": "add_perio_readings",
            "exam_id": exam_id,
            "entries": [perio_entry_on(12, &["L"], json!({ "depth_mm": 5 }))],
        }),
    )
    .await;
    let by_date = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "late-by-date",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["L"], json!({ "depth_mm": 5 })),
        ),
    )
    .await;

    assert_refusal(
        &by_id,
        "perio_exam_finished",
        "This exam is finished. Revise it with a reason.",
    );
    assert_refusal(
        &by_date,
        "perio_exam_finished",
        "This exam is finished. Revise it with a reason.",
    );
    assert_eq!(
        site_of(&read_exam(&office, &cookie).await, 12, "B")["depth_mm"],
        3
    );
}

#[tokio::test]
async fn a_finished_exam_is_revised_with_a_reason_through_the_command() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = finished_exam_of_one_site(&office, &cookie).await;

    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise-finished",
        &revise_command(&exam_id, 6, "Probe slipped"),
    )
    .await;

    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
    let exam = read_exam(&office, &cookie).await;
    assert_eq!(exam["status"], "finished");
    assert_eq!(site_of(&exam, 12, "B")["depth_mm"], 6);
}

#[tokio::test]
async fn the_exam_picker_lists_a_finished_exam_with_its_status_and_no_readings() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    finished_exam_of_one_site(&office, &cookie).await;

    let listed = listed_exams(&office, &cookie).await;

    assert_eq!(listed[0]["status"], "finished");
    assert_eq!(listed[0]["takes_readings"], false);
    assert_eq!(listed[0]["coverage"], "partial");
}

#[tokio::test]
async fn readings_for_the_date_of_a_finished_past_exam_are_refused_with_the_same_sentence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let past = json!({
        "command": "record_perio_readings",
        "input": {
            "chart_id": office.chart_id,
            "exam_on": "2026-11-01",
            "entries": [perio_entry_on(12, &["B"], json!({ "depth_mm": 3 }))]
        }
    });
    let recorded = post_command(&office, &cookie, &office.chart_id, "past-exam", &past).await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());
    let exam_id = command_result(
        &office.store,
        recorded.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let finished = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "past-finish",
        &finish_command(&exam_id, true),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());

    let late = post_command(&office, &cookie, &office.chart_id, "past-late", &past).await;

    assert_refusal(
        &late,
        "perio_exam_finished",
        "This exam is finished. Revise it with a reason.",
    );
}

const CARRY_SOURCE_DAY: &str = "2026-10-20";

fn carry_command(chart_id: &str, exam_on: &str, from_exam_id: &str) -> Value {
    json!({
        "command": "carry_forward_perio_exam",
        "input": { "chart_id": chart_id, "exam_on": exam_on, "from_exam_id": from_exam_id }
    })
}

async fn record_carry_source(office: &Office, cookie: &str) -> String {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        "carry-source",
        &json!({
            "command": "record_perio_readings",
            "input": {
                "chart_id": office.chart_id,
                "exam_on": CARRY_SOURCE_DAY,
                "entries": [
                    perio_entry_on(12, &["B"], json!({
                        "depth_mm": 5, "bleeding": true, "recession_mm": 2
                    })),
                    perio_entry_on(13, &["L"], json!({ "depth_mm": 4 })),
                ]
            }
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

async fn carried_exam(office: &Office, cookie: &str) -> (String, String, String) {
    let source = record_carry_source(office, cookie).await;
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        "carry",
        &carry_command(&office.chart_id, SERVICE_DAY, &source),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(reply.json()["undoable"], true);
    let command_id = reply.json()["command_id"].as_str().unwrap().to_string();
    let exam_id = command_result(&office.store, &command_id).await;
    (source, command_id, exam_id)
}

#[tokio::test]
async fn a_carried_exam_reads_back_its_source_and_every_carried_site_with_its_provenance() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (source, _, exam_id) = carried_exam(&office, &cookie).await;

    let exam = read_exam(&office, &cookie).await;

    assert_eq!(exam["id"], exam_id);
    assert_eq!(
        exam["carried_from"],
        json!({ "exam_id": source, "exam_on": CARRY_SOURCE_DAY })
    );
    assert_eq!(exam["sites_assessed"], 0);
    let site = site_of(&exam, 12, "B");
    assert_eq!(site["depth_mm"], 5);
    assert_eq!(site["bleeding"], true);
    assert_eq!(site["recession_mm"], 2);
    assert_eq!(site["depth_provenance"], "carried");
    assert_eq!(site["recession_provenance"], "carried");
    assert_eq!(site["bleeding_provenance"], "carried");
    assert_eq!(site["cal_mm"], Value::Null);
    assert_eq!(site["author_event_id"], Value::Null);
    assert_eq!(site["undoable_by_reader"], false);
    assert_eq!(site["undo_command_id"], Value::Null);
    assert_eq!(
        site["undo_refusal"],
        "Carried values are not entries. Record a reading to replace them."
    );
    assert_eq!(site_of(&exam, 13, "L")["depth_mm"], 4);
}

#[tokio::test]
async fn a_measured_reading_replaces_the_carried_depth_only_and_the_site_becomes_undoable() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    carried_exam(&office, &cookie).await;
    let measured = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "measure",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_eq!(measured.status, StatusCode::OK, "{}", measured.json());

    let exam = read_exam(&office, &cookie).await;

    let site = site_of(&exam, 12, "B");
    assert_eq!(site["depth_mm"], 3);
    assert_eq!(site["depth_provenance"], "measured");
    assert_eq!(site["recession_mm"], 2);
    assert_eq!(site["recession_provenance"], "carried");
    assert_eq!(site["bleeding"], false);
    assert_eq!(site["bleeding_provenance"], "measured");
    assert_eq!(site["cal_mm"], Value::Null);
    assert_eq!(site["undoable_by_reader"], true);
    assert_eq!(
        site["undo_command_id"],
        measured.json()["command_id"].as_str().unwrap()
    );
    assert_eq!(exam["sites_assessed"], 1);
    assert_eq!(site_of(&exam, 13, "L")["depth_provenance"], "carried");
}

#[tokio::test]
async fn the_carry_undo_works_until_a_reading_stands_and_then_is_refused() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, carry_command_id, exam_id) = carried_exam(&office, &cookie).await;
    let measured = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "measure",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_eq!(measured.status, StatusCode::OK);
    let undo = json!({
        "command": "undo", "undone_command_id": carry_command_id, "reason": "Started from the wrong exam"
    });

    let refused = post_command(&office, &cookie, &office.chart_id, "undo-refused", &undo).await;

    assert_refusal(
        &refused,
        "perio_carry_not_undoable",
        "Readings stand on this exam, so the carry-forward can't be undone. Mark the exam entered in error instead.",
    );
    let undone_reading = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "undo-reading",
        &json!({
            "command": "undo",
            "undone_command_id": measured.json()["command_id"],
            "reason": "x"
        }),
    )
    .await;
    assert_eq!(undone_reading.status, StatusCode::OK);
    let undone = post_command(&office, &cookie, &office.chart_id, "undo-carry", &undo).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.json());
    assert_eq!(
        text(
            &office.store,
            "SELECT status FROM perio_exam WHERE id = ?1",
            &exam_id
        )
        .await,
        "entered_in_error"
    );
}

#[tokio::test]
async fn carrying_forward_onto_a_date_with_an_exam_says_today_only_when_it_is_today() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let source = record_carry_source(&office, &cookie).await;
    let sameday = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "sameday",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(12, &["B"], json!({ "depth_mm": 3 })),
        ),
    )
    .await;
    assert_eq!(sameday.status, StatusCode::OK);

    let today = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry-today",
        &carry_command(&office.chart_id, SERVICE_DAY, &source),
    )
    .await;
    let source_day = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry-source-day",
        &carry_command(&office.chart_id, CARRY_SOURCE_DAY, &source),
    )
    .await;

    assert_refusal(
        &today,
        "perio_exam_on_date",
        "Today already has an exam. Carry forward before the first reading.",
    );
    assert_refusal(
        &source_day,
        "perio_exam_on_date",
        "That date already has an exam. Carry forward before the first reading.",
    );
}

#[tokio::test]
async fn an_invalid_source_is_refused_and_a_date_with_an_exam_is_named_first_when_both_hold() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, exam_id) = record_exam_with_command(&office, &cookie, "today-exam").await;

    let both = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "both",
        &carry_command(&office.chart_id, SERVICE_DAY, "01JA00000000000000000FFFFF"),
    )
    .await;
    let source_only = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "source-only",
        &carry_command(&office.chart_id, "2026-10-01", &exam_id),
    )
    .await;

    assert_refusal(
        &both,
        "perio_exam_on_date",
        "Today already has an exam. Carry forward before the first reading.",
    );
    assert_refusal(
        &source_only,
        "perio_source_invalid",
        "Carry forward from an earlier exam of this chart that is not entered in error.",
    );
}

#[tokio::test]
async fn a_carry_command_naming_another_chart_is_refused_as_a_chart_mismatch() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let source = record_carry_source(&office, &cookie).await;
    let other = another_chart(&office).await;

    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry-other",
        &carry_command(&other, SERVICE_DAY, &source),
    )
    .await;

    assert_chart_mismatch(&reply);
}

#[tokio::test]
async fn a_past_exam_read_carries_provenance_too() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, _, exam_id) = carried_exam(&office, &cookie).await;

    let shown = send(
        &office.app,
        get(
            &format!("{}/exams/{exam_id}", perio_path(&office.chart_id)),
            &cookie,
        ),
    )
    .await
    .json();

    assert_eq!(site_of(&shown, 12, "B")["depth_provenance"], "carried");
    assert_eq!(shown["carried_from"]["exam_on"], CARRY_SOURCE_DAY);
}

#[tokio::test]
async fn the_exam_list_offers_the_latest_earlier_exam_as_the_carry_source_and_counts_no_carried_site()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let source = record_carry_source(&office, &cookie).await;

    let before = listed_exams(&office, &cookie).await;
    carried_exam_from(&office, &cookie, &source).await;
    let after = listed_exams(&office, &cookie).await;

    assert_eq!(before[0]["id"], source);
    assert_eq!(before[0]["carry_source"], true);
    assert_eq!(after[0]["exam_on"], SERVICE_DAY);
    assert_eq!(after[0]["carry_source"], false);
    assert_eq!(
        (
            after[0]["site_count"].clone(),
            after[0]["sites_assessed"].clone()
        ),
        (json!(0), json!(0))
    );
    assert_eq!(after[1]["id"], source);
    assert_eq!(after[1]["carry_source"], true);
}

async fn carried_exam_from(office: &Office, cookie: &str, source: &str) {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        "carry",
        &carry_command(&office.chart_id, SERVICE_DAY, source),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
}

#[tokio::test]
async fn a_source_with_no_measured_sites_is_refused_and_the_list_offers_the_older_measured_exam() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let measured = record_carry_source(&office, &cookie).await;
    let carried_only = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry-middle",
        &carry_command(&office.chart_id, "2026-10-27", &measured),
    )
    .await;
    assert_eq!(
        carried_only.status,
        StatusCode::OK,
        "{}",
        carried_only.json()
    );
    let middle = command_result(
        &office.store,
        carried_only.json()["command_id"].as_str().unwrap(),
    )
    .await;

    let listed = listed_exams(&office, &cookie).await;
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry-from-carried",
        &carry_command(&office.chart_id, SERVICE_DAY, &middle),
    )
    .await;

    assert_eq!(listed[0]["id"], middle);
    assert_eq!(listed[0]["carry_source"], false);
    assert_eq!(listed[1]["id"], measured);
    assert_eq!(listed[1]["carry_source"], true);
    assert_refusal(
        &refused,
        "perio_source_invalid",
        "Carry forward from an earlier exam of this chart that is not entered in error.",
    );
}

async fn undo_of_carry(office: &Office, cookie: &str, carry_command_id: &str, key: &str) -> Reply {
    post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &json!({ "command": "undo", "undone_command_id": carry_command_id, "reason": "Wrong exam" }),
    )
    .await
}

#[tokio::test]
async fn undoing_a_carry_after_staging_with_no_readings_names_the_stage() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, carry_command_id, exam_id) = carried_exam(&office, &cookie).await;
    let staged = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "stage",
        &stage_command(&exam_id, 2, "B"),
    )
    .await;
    assert_eq!(staged.status, StatusCode::OK, "{}", staged.json());

    let refused = undo_of_carry(&office, &cookie, &carry_command_id, "undo").await;

    assert_refusal(
        &refused,
        "perio_carry_not_undoable",
        "This exam was staged after the carry-forward, so it can't be undone. Mark the exam entered in error instead.",
    );
}

#[tokio::test]
async fn undoing_a_carry_after_finishing_with_no_readings_names_the_finish() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let (_, carry_command_id, exam_id) = carried_exam(&office, &cookie).await;
    let finished = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish",
        &finish_command(&exam_id, true),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());

    let refused = undo_of_carry(&office, &cookie, &carry_command_id, "undo").await;

    assert_refusal(
        &refused,
        "perio_carry_not_undoable",
        "This exam was finished after the carry-forward, so it can't be undone. Mark the exam entered in error instead.",
    );
}

#[tokio::test]
async fn carrying_forward_onto_a_date_with_a_finished_exam_says_the_exam_is_finished() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let source = record_carry_source(&office, &cookie).await;
    let (_, finished_id) = record_exam_with_command(&office, &cookie, "today-exam").await;
    let finished = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "finish",
        &finish_command(&finished_id, true),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());

    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry",
        &carry_command(&office.chart_id, SERVICE_DAY, &source),
    )
    .await;

    assert_refusal(
        &refused,
        "perio_exam_finished",
        "This exam is finished. Revise it with a reason.",
    );
}

fn bone_loss_command(exam_id: &str, bone_loss_pct: i64) -> Value {
    json!({ "command": "record_bone_loss", "exam_id": exam_id, "bone_loss_pct": bone_loss_pct })
}

fn evidence_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio/staging-evidence")
}

async fn read_evidence(office: &Office, cookie: &str) -> Reply {
    send(&office.app, get(&evidence_path(&office.chart_id), cookie)).await
}

async fn missing_tooth_with_cause(
    office: &Office,
    cookie: &str,
    tooth: &str,
    missing_reason: Option<&str>,
) -> String {
    let mut command = finding(&office.chart_id, "missing", tooth, None);
    command["input"]["missing_reason"] = json!(missing_reason);
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        &format!("missing-{tooth}"),
        &command,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

#[tokio::test]
async fn recording_bone_loss_shows_on_the_exam_read_and_a_later_value_replaces_it() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    assert_eq!(
        read_exam(&office, &cookie).await["bone_loss_pct"],
        Value::Null
    );
    for (key, percent) in [("first", 33), ("second", 0)] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &bone_loss_command(&exam_id, percent),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
        assert_eq!(reply.json()["undoable"], false);
        assert_eq!(read_exam(&office, &cookie).await["bone_loss_pct"], percent);
    }
    assert!(
        read_exam(&office, &cookie).await["allowed_actions"]
            .as_array()
            .unwrap()
            .contains(&json!("bone_loss_recorded"))
    );
}

#[tokio::test]
async fn bone_loss_outside_zero_to_one_hundred_is_refused_with_its_sentence_for_each_side() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    for (key, percent) in [("over", 101), ("under", -1)] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &bone_loss_command(&exam_id, percent),
        )
        .await;
        assert_refusal(
            &reply,
            "bone_loss_out_of_range",
            "Bone loss is a whole percentage from 0 to 100.",
        );
    }
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_exam WHERE bone_loss_pct IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn an_out_of_range_percent_and_an_exam_entered_in_error_are_refused_as_out_of_range_first() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let withdrawn = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "withdraw",
        &json!({ "command": "enter_in_error", "stream": { "perio_exam": exam_id }, "reason": "wrong chart" }),
    )
    .await;
    assert_eq!(withdrawn.status, StatusCode::OK);
    let both = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "both",
        &bone_loss_command(&exam_id, 400),
    )
    .await;
    assert_refusal(
        &both,
        "bone_loss_out_of_range",
        "Bone loss is a whole percentage from 0 to 100.",
    );
    let state_only = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "state",
        &bone_loss_command(&exam_id, 40),
    )
    .await;
    assert_refusal(
        &state_only,
        "entry_entered_in_error",
        "That entry has already been marked as entered in error.",
    );
}

#[tokio::test]
async fn bone_loss_needs_chart_record_and_an_exam_of_this_chart() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let viewer = self::cookie(&office.app, CHART_ONLY).await;
    let denied = post_command(
        &office,
        &viewer,
        &office.chart_id,
        "denied",
        &bone_loss_command(&exam_id, 20),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json()["error"], "forbidden");
    assert_eq!(
        audits(&office.store, CHART_ONLY, "record_bone_loss").await,
        vec![(
            "denied".to_string(),
            Some("chart.record".to_string()),
            "command".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
    let other = another_chart(&office).await;
    let elsewhere = post_command(
        &office,
        &cookie,
        &other,
        "elsewhere",
        &bone_loss_command(&exam_id, 20),
    )
    .await;
    assert_chart_mismatch(&elsewhere);
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM perio_exam WHERE bone_loss_pct IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn the_staging_evidence_names_every_input_the_server_holds_and_suggests_nothing() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let deep = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "deep",
        &perio_readings_with(
            &office.chart_id,
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 5, "recession_mm": 2 })),
        ),
    )
    .await;
    assert_eq!(deep.status, StatusCode::OK, "{}", deep.json());
    let bone = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "bone",
        &bone_loss_command(&exam_id, 38),
    )
    .await;
    assert_eq!(bone.status, StatusCode::OK);
    let periodontal = missing_tooth_with_cause(&office, &cookie, "5", Some("periodontal")).await;
    let extracted = missing_tooth_with_cause(&office, &cookie, "12", Some("extracted")).await;
    let congenital = missing_tooth_with_cause(&office, &cookie, "1", Some("congenital")).await;
    for (key, name, detail) in [
        ("tobacco", "tobacco", "10+/day"),
        ("diabetes", "diabetes", "7.2"),
    ] {
        let flag = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &record_history("risk_flag", name, Some(detail)),
        )
        .await;
        assert_eq!(flag.status, StatusCode::OK, "{}", flag.json());
    }
    let reply = read_evidence(&office, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({
            "exam_id": exam_id,
            "exam_on": SERVICE_DAY,
            "worst_attachment": { "cal_mm": 7, "tooth": 3, "site": "MB" },
            "bone_loss_pct": 38,
            "tooth_loss": {
                "periodontal": [{ "tooth": 5, "reason": "periodontal", "finding_id": periodontal, "procedure_id": null }],
                "cause_not_recorded": [{ "tooth": 12, "reason": "extracted", "finding_id": extracted, "procedure_id": null }],
                "not_counted": [{ "tooth": 1, "reason": "congenital", "finding_id": congenital, "procedure_id": null }],
            },
            "tobacco": "10+/day",
            "diabetes": "7.2",
            "stage": null,
            "grade": null,
        })
    );
}

#[tokio::test]
async fn a_tooth_made_missing_by_a_completed_extraction_is_listed_as_cause_not_recorded_without_a_finding()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let procedure_id = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    let reply = read_evidence(&office, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json()["tooth_loss"],
        json!({
            "periodontal": [],
            "cause_not_recorded": [{
                "tooth": 19,
                "reason": "extracted",
                "finding_id": null,
                "procedure_id": procedure_id,
            }],
            "not_counted": [],
        })
    );
}

#[tokio::test]
async fn the_staging_evidence_of_a_chart_without_an_exam_is_null_and_of_a_bare_exam_names_what_is_missing()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    assert_eq!(read_evidence(&office, &cookie).await.json(), Value::Null);
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    assert_eq!(
        read_evidence(&office, &cookie).await.json(),
        json!({
            "exam_id": exam_id,
            "exam_on": SERVICE_DAY,
            "worst_attachment": null,
            "bone_loss_pct": null,
            "tooth_loss": { "periodontal": [], "cause_not_recorded": [], "not_counted": [] },
            "tobacco": null,
            "diabetes": null,
            "stage": null,
            "grade": null,
        })
    );
}

#[tokio::test]
async fn the_staging_evidence_needs_chart_view_and_the_denial_and_the_read_are_audited() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let front_desk = self::cookie(&office.app, FRONT_DESK).await;
    let denied = read_evidence(&office, &front_desk).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json()["error"], "forbidden");
    assert_eq!(
        audits(&office.store, FRONT_DESK, "staging_evidence").await,
        vec![(
            "denied".to_string(),
            Some("chart.view".to_string()),
            "chart".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
    assert_eq!(read_evidence(&office, &cookie).await.status, StatusCode::OK);
    assert_eq!(
        audits(&office.store, CLINICIAN, "staging_evidence").await,
        vec![(
            "success".to_string(),
            None,
            "chart".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
}

fn missing_reason_command(finding_id: &str, missing_reason: &str, reason: &str) -> Value {
    json!({
        "command": "revise_missing_reason",
        "finding_id": finding_id,
        "missing_reason": missing_reason,
        "reason": reason,
    })
}

fn extraction_cause_command(procedure_id: &str, missing_reason: &str, reason: &str) -> Value {
    json!({
        "command": "revise_missing_reason",
        "procedure_id": procedure_id,
        "missing_reason": missing_reason,
        "reason": reason,
    })
}

async fn extraction_through_the_api(
    office: &Office,
    cookie: &str,
    key: &str,
    tooth: &str,
) -> String {
    office
        .store
        .call(|db| {
            execute!(db, "INSERT OR IGNORE INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) VALUES ('fx-extraction', ?1, 'D7140', 'tooth', 'extraction')", [PRACTICE]);
            execute!(db, "INSERT OR IGNORE INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES ('fx-extraction', 2026, '2026-01-01', 'D7140')", ());
        })
        .await
        .unwrap();
    let mut extraction = completed(
        "complete_procedure",
        &office.chart_id,
        "fx-extraction",
        tooth,
    );
    extraction["input"]["service_date"] = json!("2026-09-14");
    extraction["input"]["target"] = target(tooth, None);
    let reply = post_command(office, cookie, &office.chart_id, key, &extraction).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

#[tokio::test]
async fn revising_the_cause_of_a_missing_tooth_moves_it_in_the_staging_evidence() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let finding_id = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    let before = read_evidence(&office, &cookie).await.json();
    assert_eq!(
        before["tooth_loss"]["cause_not_recorded"],
        json!([{ "tooth": 12, "reason": null, "finding_id": finding_id, "procedure_id": null }])
    );
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "cause",
        &missing_reason_command(&finding_id, "periodontal", "chart review"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let after = read_evidence(&office, &cookie).await.json();
    assert_eq!(
        after["tooth_loss"]["periodontal"],
        json!([{ "tooth": 12, "reason": "periodontal", "finding_id": finding_id, "procedure_id": null }])
    );
    assert_eq!(after["tooth_loss"]["cause_not_recorded"], json!([]));
    assert_eq!(
        audits(&office.store, CLINICIAN, "revise_missing_reason")
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn a_cause_is_refused_without_a_reason_on_a_finding_that_is_not_missing_and_on_another_chart()
{
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let finding_id = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    let blank = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "blank",
        &missing_reason_command(&finding_id, "trauma", "  "),
    )
    .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(blank.json()["error"], "reason_required");
    assert_eq!(blank.json()["message"], "Enter a reason for this change.");
    let fracture = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "fracture",
        &finding(&office.chart_id, "fracture", "13", None),
    )
    .await;
    let fracture_id = command_result(
        &office.store,
        fracture.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let not_missing = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "not-missing",
        &missing_reason_command(&fracture_id, "trauma", "fall"),
    )
    .await;
    assert_refusal(
        &not_missing,
        "missing_reason_not_allowed",
        "A missing-tooth reason is only allowed when recording a missing tooth.",
    );
    let other = another_chart(&office).await;
    let elsewhere = post_command(
        &office,
        &cookie,
        &other,
        "elsewhere",
        &missing_reason_command(&finding_id, "trauma", "fall"),
    )
    .await;
    assert_chart_mismatch(&elsewhere);
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM finding WHERE missing_reason IS NOT NULL"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn a_cause_needs_chart_correct_own_and_is_audited_denied_without_it() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let finding_id = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let viewer = self::cookie(&office.app, CHART_ONLY).await;
    let denied = post_command(
        &office,
        &viewer,
        &office.chart_id,
        "denied",
        &missing_reason_command(&finding_id, "trauma", "fall"),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        audits(&office.store, CHART_ONLY, "revise_missing_reason").await,
        vec![(
            "denied".to_string(),
            Some("chart.correct_own".to_string()),
            "command".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
}

#[tokio::test]
async fn stating_the_cause_of_an_extraction_moves_it_between_groups_and_is_audited_on_the_procedure()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let gum_disease = extraction_through_the_api(&office, &cookie, "extract-19", "19").await;
    let wisdom = extraction_through_the_api(&office, &cookie, "extract-32", "32").await;
    let silent = extraction_through_the_api(&office, &cookie, "extract-30", "30").await;
    let braces = missing_tooth_with_cause(&office, &cookie, "5", Some("periodontal")).await;
    for (key, procedure_id, cause) in [
        ("cause-19", &gum_disease, "periodontal"),
        ("cause-32", &wisdom, "other"),
    ] {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            key,
            &extraction_cause_command(procedure_id, cause, "operative note"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    }
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "cause-5",
        &missing_reason_command(&braces, "other", "orthodontic"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(
        read_evidence(&office, &cookie).await.json()["tooth_loss"],
        json!({
            "periodontal": [{
                "tooth": 19, "reason": "periodontal", "finding_id": null, "procedure_id": gum_disease
            }],
            "cause_not_recorded": [{
                "tooth": 30, "reason": "extracted", "finding_id": null, "procedure_id": silent
            }],
            "not_counted": [
                { "tooth": 5, "reason": "other", "finding_id": braces, "procedure_id": null },
                { "tooth": 32, "reason": "other", "finding_id": null, "procedure_id": wisdom },
            ],
        })
    );
    assert_eq!(
        count(
            &office.store,
            &format!(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'revise_missing_reason' \
                 AND outcome = 'success' AND target_table = 'procedure' \
                 AND target_id = '{gum_disease}'"
            )
        )
        .await,
        1
    );
    assert_eq!(
        audits(&office.store, CLINICIAN, "revise_missing_reason")
            .await
            .len(),
        3
    );
    assert_eq!(
        audits(&office.store, CLINICIAN, "revise_procedure")
            .await
            .len(),
        0
    );
}

#[tokio::test]
async fn a_cause_command_names_one_extraction_or_one_missing_tooth_and_each_refusal_says_why() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let extraction = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    let missing = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    office
        .store
        .call(|db| {
            execute!(db, "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')", (RESTORATION, PRACTICE));
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    let filling = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "filling",
        &completed("complete_procedure", &office.chart_id, RESTORATION, "3"),
    )
    .await;
    assert_eq!(filling.status, StatusCode::OK, "{}", filling.json());
    let filling = command_result(
        &office.store,
        filling.json()["command_id"].as_str().unwrap(),
    )
    .await;
    let mut both = extraction_cause_command(&extraction, "periodontal", "note");
    both["finding_id"] = json!(missing);
    let neither = json!({
        "command": "revise_missing_reason",
        "missing_reason": "periodontal",
        "reason": "note",
    });
    let one_entry = "Choose one missing tooth or one extraction to give a cause.";
    let not_an_extraction = "Only an extraction can be given a cause. Choose an extraction.";
    let outside_set =
        "Choose periodontal, caries, trauma, unknown or other as the cause of an extraction.";
    let mut cases = vec![
        ("both", both, "cause_needs_one_entry", one_entry),
        ("neither", neither, "cause_needs_one_entry", one_entry),
        (
            "filling",
            extraction_cause_command(&filling, "periodontal", "note"),
            "cause_needs_extraction",
            not_an_extraction,
        ),
    ];
    for refused in ["extracted", "congenital", "exfoliated"] {
        cases.push((
            refused,
            extraction_cause_command(&extraction, refused, "note"),
            "cause_not_offered_for_extraction",
            outside_set,
        ));
    }
    for (key, command, code, message) in &cases {
        let reply = post_command(&office, &cookie, &office.chart_id, key, command).await;
        assert_refusal(&reply, code, message);
    }
    let blank = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "blank",
        &extraction_cause_command(&extraction, "periodontal", "  "),
    )
    .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(blank.json()["error"], "reason_required");
    let other_chart = another_chart(&office).await;
    let elsewhere = post_command(
        &office,
        &cookie,
        &other_chart,
        "elsewhere",
        &extraction_cause_command(&extraction, "periodontal", "note"),
    )
    .await;
    assert_chart_mismatch(&elsewhere);
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM procedure WHERE missing_reason IS NOT NULL"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'cause_revised'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn an_extraction_cause_needs_chart_correct_own_and_is_audited_denied_without_it() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let extraction = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    office
        .store
        .call(|db| {
            grant(
                db,
                CHART_ONLY,
                "Chart only",
                CHART_ONLY_ROLE,
                "chart.view",
                None,
            );
        })
        .await
        .unwrap();
    let viewer = self::cookie(&office.app, CHART_ONLY).await;
    let denied = post_command(
        &office,
        &viewer,
        &office.chart_id,
        "denied",
        &extraction_cause_command(&extraction, "periodontal", "note"),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        audits(&office.store, CHART_ONLY, "revise_missing_reason").await,
        vec![(
            "denied".to_string(),
            Some("chart.correct_own".to_string()),
            "command".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
    assert_eq!(
        count(
            &office.store,
            "SELECT COUNT(*) FROM procedure WHERE missing_reason IS NOT NULL"
        )
        .await,
        0
    );
}

const CHANGED_AFTER_RECORDED: &str = "That entry was changed after it was recorded, so it cannot be undone. Correct it or mark it entered in error instead.";
const CHANGED_AFTER_RECORDED_PLAN: &str =
    "That entry was changed after it was recorded, so it cannot be undone.";

async fn filling_through_the_api(office: &Office, cookie: &str, key: &str, tooth: &str) -> String {
    office
        .store
        .call(|db| {
            execute!(db, "INSERT OR IGNORE INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')", (RESTORATION, PRACTICE));
            execute!(db, "INSERT OR IGNORE INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES (?1, 2026, '2026-01-01', 'FX4')", [RESTORATION]);
        })
        .await
        .unwrap();
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &completed("complete_procedure", &office.chart_id, RESTORATION, tooth),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await
}

async fn undo_reply(office: &Office, cookie: &str, key: &str, command_id: &str) -> Reply {
    post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &json!({ "command": "undo", "undone_command_id": command_id, "reason": "wrong entry" }),
    )
    .await
}

async fn creating_command_of(office: &Office, procedure_id: &str) -> String {
    text(
        &office.store,
        "SELECT command_id FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
        procedure_id,
    )
    .await
}

#[tokio::test]
async fn undoing_an_extraction_after_its_cause_was_stated_says_it_was_changed_and_names_the_next_step()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let extraction = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    let reply = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "cause",
        &extraction_cause_command(&extraction, "periodontal", "note"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let completing = creating_command_of(&office, &extraction).await;
    let undone = undo_reply(&office, &cookie, "undo", &completing).await;
    assert_refusal(
        &undone,
        "stream_changed_after_command",
        CHANGED_AFTER_RECORDED,
    );
    let corrected = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "correct",
        &json!({
            "command": "revise_procedure",
            "procedure_id": extraction,
            "target": target("18", None),
            "reason": "wrong tooth",
        }),
    )
    .await;
    assert_eq!(corrected.status, StatusCode::OK, "{}", corrected.json());
    let mistaken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mistake",
        &json!({ "command": "enter_in_error", "stream": { "procedure": extraction }, "reason": "wrong patient" }),
    )
    .await;
    assert_eq!(mistaken.status, StatusCode::OK, "{}", mistaken.json());
}

#[tokio::test]
async fn undoing_a_revised_procedure_says_it_was_changed_and_names_the_next_step() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let procedure_id = filling_through_the_api(&office, &cookie, "filling", "3").await;
    let revised = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "revise",
        &json!({
            "command": "revise_procedure",
            "procedure_id": procedure_id,
            "target": target("4", Some("O")),
            "reason": "wrong tooth",
        }),
    )
    .await;
    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
    let completing = creating_command_of(&office, &procedure_id).await;
    let undone = undo_reply(&office, &cookie, "undo", &completing).await;
    assert_refusal(
        &undone,
        "stream_changed_after_command",
        CHANGED_AFTER_RECORDED,
    );
}

async fn entry_actions(office: &Office, cookie: &str) -> Vec<(String, Value)> {
    let reply = send(
        &office.app,
        get(&format!("/api/charts/{}/entries", office.chart_id), cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["id"].as_str().unwrap().to_string(),
                entry["allowed_actions"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_chart_entry_lists_cause_revised_only_for_a_completed_extraction() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let filling = filling_through_the_api(&office, &cookie, "filling", "3").await;
    office
        .store
        .call(|db| {
            execute!(db, "INSERT OR IGNORE INTO procedurecode (id, practice_id, code, treatment_area, chart_effect) VALUES ('fx-extraction', ?1, 'D7140', 'tooth', 'extraction')", [PRACTICE]);
            execute!(db, "INSERT OR IGNORE INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES ('fx-extraction', 2026, '2026-01-01', 'D7140')", ());
        })
        .await
        .unwrap();
    let planned = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "plan-extraction",
        &plan_item("fx-extraction"),
    )
    .await;
    assert_eq!(planned.status, StatusCode::OK, "{}", planned.json());
    let with_plan = entry_actions(&office, &cookie).await;
    assert_eq!(
        with_plan,
        vec![(filling.clone(), json!(["revised", "entered_in_error"]))]
    );
    let extraction = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    let listed = entry_actions(&office, &cookie).await;
    assert_eq!(listed.len(), 2);
    for (id, actions) in &listed {
        let expected = if *id == extraction {
            json!(["revised", "cause_revised", "entered_in_error"])
        } else {
            json!(["revised", "entered_in_error"])
        };
        assert_eq!(*actions, expected, "{id}");
    }
    let mistaken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mistake",
        &json!({ "command": "enter_in_error", "stream": { "procedure": extraction }, "reason": "wrong tooth" }),
    )
    .await;
    assert_eq!(mistaken.status, StatusCode::OK, "{}", mistaken.json());
    let after = entry_actions(&office, &cookie).await;
    assert!(
        after
            .iter()
            .all(|(id, actions)| *id != extraction || *actions == json!([]))
    );
    assert!(after.iter().all(|(_, actions)| {
        !actions
            .as_array()
            .unwrap()
            .contains(&json!("cause_revised"))
    }));
}

async fn failed_cause_audits(office: &Office) -> i64 {
    count(
        &office.store,
        "SELECT COUNT(*) FROM audit_event WHERE action = 'revise_missing_reason' \
         AND outcome = 'failed' AND target_table = 'command'",
    )
    .await
}

#[tokio::test]
async fn a_cause_command_naming_both_ids_or_neither_writes_one_failed_audit_row_and_a_body_error_none()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let extraction = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    let missing = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    let mut both = extraction_cause_command(&extraction, "periodontal", "note");
    both["finding_id"] = json!(missing);
    let neither = json!({
        "command": "revise_missing_reason",
        "missing_reason": "periodontal",
        "reason": "note",
    });
    let mut counted = failed_cause_audits(&office).await;
    assert_eq!(counted, 0);
    for (key, command) in [("both", both), ("neither", neither)] {
        let reply = post_command(&office, &cookie, &office.chart_id, key, &command).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(reply.json()["error"], "cause_needs_one_entry", "{key}");
        counted += 1;
        assert_eq!(failed_cause_audits(&office).await, counted, "{key}");
    }
    let shapeless = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "shapeless",
        &json!({ "command": "revise_missing_reason", "procedure_id": extraction, "reason": "note" }),
    )
    .await;
    assert!(shapeless.status.is_client_error());
    assert_ne!(shapeless.status, StatusCode::CONFLICT);
    assert_eq!(failed_cause_audits(&office).await, counted);
}

#[tokio::test]
async fn a_missing_finding_still_takes_each_of_its_own_values_through_the_api() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_exam_for_staging(&office, &cookie).await;
    let finding_id = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    for (index, (value, group)) in [
        ("extracted", "cause_not_recorded"),
        ("congenital", "not_counted"),
        ("exfoliated", "not_counted"),
        ("periodontal", "periodontal"),
        ("caries", "not_counted"),
        ("trauma", "not_counted"),
        ("unknown", "cause_not_recorded"),
        ("other", "not_counted"),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = post_command(
            &office,
            &cookie,
            &office.chart_id,
            &format!("finding-value-{index}"),
            &missing_reason_command(&finding_id, value, "chart review"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{value}: {}", reply.json());
        let loss = read_evidence(&office, &cookie).await.json()["tooth_loss"].clone();
        for name in ["periodontal", "cause_not_recorded", "not_counted"] {
            let expected = if name == group {
                json!([{ "tooth": 12, "reason": value, "finding_id": finding_id, "procedure_id": null }])
            } else {
                json!([])
            };
            assert_eq!(loss[name], expected, "{value} in {name}");
        }
    }
}

#[tokio::test]
async fn undoing_a_procedure_already_entered_in_error_says_so_and_suggests_no_step() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let procedure_id = filling_through_the_api(&office, &cookie, "filling", "3").await;
    let mistaken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mistake",
        &json!({ "command": "enter_in_error", "stream": { "procedure": procedure_id }, "reason": "wrong patient" }),
    )
    .await;
    assert_eq!(mistaken.status, StatusCode::OK, "{}", mistaken.json());
    let completing = creating_command_of(&office, &procedure_id).await;
    let undone = undo_reply(&office, &cookie, "undo", &completing).await;
    assert_refusal(
        &undone,
        "entry_entered_in_error",
        "That entry has already been marked as entered in error.",
    );
}

#[tokio::test]
async fn a_code_whose_text_says_extraction_but_has_no_chart_effect_is_not_offered_a_cause() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    office
        .store
        .call(|db| {
            execute!(db, "INSERT INTO procedurecode (id, practice_id, code, treatment_area) VALUES ('fx-lookalike', ?1, 'extraction', 'tooth')", [PRACTICE]);
            execute!(db, "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) VALUES ('fx-lookalike', 2026, '2026-01-01', 'extraction')", ());
        })
        .await
        .unwrap();
    let mut lookalike = completed("complete_procedure", &office.chart_id, "fx-lookalike", "3");
    lookalike["input"]["target"] = target("3", None);
    let reply = post_command(&office, &cookie, &office.chart_id, "lookalike", &lookalike).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let lookalike_id =
        command_result(&office.store, reply.json()["command_id"].as_str().unwrap()).await;
    let real = extraction_through_the_api(&office, &cookie, "extract", "19").await;
    for (id, actions) in entry_actions(&office, &cookie).await {
        let expected = if id == real {
            json!(["revised", "cause_revised", "entered_in_error"])
        } else {
            json!(["revised", "entered_in_error"])
        };
        assert_eq!(actions, expected, "{id}");
    }
    let refused = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "cause-lookalike",
        &extraction_cause_command(&lookalike_id, "periodontal", "note"),
    )
    .await;
    assert_refusal(
        &refused,
        "cause_needs_extraction",
        "Only an extraction can be given a cause. Choose an extraction.",
    );
    let accepted = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "cause-real",
        &extraction_cause_command(&real, "periodontal", "note"),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.json());
}

#[tokio::test]
async fn undoing_a_finding_already_entered_in_error_says_so_and_suggests_no_step() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let finding_id = missing_tooth_with_cause(&office, &cookie, "12", None).await;
    let mistaken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mistake",
        &json!({ "command": "enter_in_error", "stream": { "finding": finding_id }, "reason": "wrong patient" }),
    )
    .await;
    assert_eq!(mistaken.status, StatusCode::OK, "{}", mistaken.json());
    let completing = creating_command_of(&office, &finding_id).await;
    let undone = undo_reply(&office, &cookie, "undo", &completing).await;
    assert_refusal(
        &undone,
        "entry_entered_in_error",
        "That entry has already been marked as entered in error.",
    );
}

#[tokio::test]
async fn undoing_a_perio_exam_already_entered_in_error_says_so_and_suggests_no_step() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let mistaken = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "mistake",
        &json!({ "command": "enter_in_error", "stream": { "perio_exam": exam_id }, "reason": "wrong patient" }),
    )
    .await;
    assert_eq!(mistaken.status, StatusCode::OK, "{}", mistaken.json());
    let recording = creating_command_of(&office, &exam_id).await;
    let undone = undo_reply(&office, &cookie, "undo", &recording).await;
    assert_refusal(
        &undone,
        "entry_entered_in_error",
        "That entry has already been marked as entered in error.",
    );
}

const COMPARISON_PREVIOUS_DAY: &str = "2026-06-02";

fn comparison_path(chart_id: &str, exam_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio/exams/{exam_id}/comparison")
}

async fn record_readings_on(
    office: &Office,
    cookie: &str,
    key: &str,
    exam_on: &str,
    entries: Vec<Value>,
) {
    let reply = post_command(
        office,
        cookie,
        &office.chart_id,
        key,
        &json!({
            "command": "record_perio_readings",
            "input": { "chart_id": office.chart_id, "exam_on": exam_on, "entries": entries }
        }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
}

async fn exam_id_on(office: &Office, exam_on: &str) -> String {
    let exam_on = exam_on.to_string();
    office
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT id FROM perio_exam WHERE exam_on = ?1",
                    [&exam_on],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn finding_on(
    office: &Office,
    cookie: &str,
    key: &str,
    finding_type: &str,
    tooth: &str,
    observed_on: &str,
) {
    let mut command = finding(&office.chart_id, finding_type, tooth, None);
    command["input"]["observed_on"] = json!(observed_on);
    let reply = post_command(office, cookie, &office.chart_id, key, &command).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
}

fn compared_site(comparison: &Value, tooth: u64, site: &str) -> Value {
    comparison["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|compared| compared["tooth"] == tooth && compared["site"] == site)
        .unwrap()
        .clone()
}

fn compared_tooth(comparison: &Value, tooth: u64) -> Value {
    comparison["teeth"]
        .as_array()
        .unwrap()
        .iter()
        .find(|compared| compared["tooth"] == tooth)
        .unwrap_or_else(|| panic!("no tooth {tooth}"))
        .clone()
}

#[tokio::test]
async fn the_comparison_payload_names_both_depths_of_every_site_with_their_states_and_the_signed_change()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    finding_on(
        &office,
        &cookie,
        "implant-9",
        "existing_implant",
        "9",
        SERVICE_DAY,
    )
    .await;
    finding_on(&office, &cookie, "gone-10", "missing", "10", "2026-01-01").await;
    finding_on(
        &office,
        &cookie,
        "implant-10",
        "existing_implant",
        "10",
        SERVICE_DAY,
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "previous",
        COMPARISON_PREVIOUS_DAY,
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 4 })),
            perio_entry_on(3, &["B"], json!({ "under_threshold": true })),
            perio_entry_on(3, &["L"], json!({ "depth_mm": 5 })),
            perio_entry_on(3, &["DL"], json!({ "depth_mm": 6 })),
            perio_entry_on(9, &["B"], json!({ "depth_mm": 4 })),
        ],
    )
    .await;
    let previous_id = exam_id_on(&office, COMPARISON_PREVIOUS_DAY).await;
    let carried = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry",
        &carry_command(&office.chart_id, SERVICE_DAY, &previous_id),
    )
    .await;
    assert_eq!(carried.status, StatusCode::OK, "{}", carried.json());
    record_readings_on(
        &office,
        &cookie,
        "shown",
        SERVICE_DAY,
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 6 })),
            perio_entry_on(3, &["B"], json!({ "depth_mm": 5 })),
            perio_entry_on(3, &["DB"], json!({ "depth_mm": 3 })),
            perio_entry_on(3, &["DL"], json!({ "under_threshold": true })),
            perio_entry_on(9, &["B"], json!({ "depth_mm": 7 })),
            perio_entry_on(10, &["B"], json!({ "depth_mm": 5 })),
        ],
    )
    .await;
    let shown_id = exam_id_on(&office, SERVICE_DAY).await;

    let reply = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &shown_id), &cookie),
    )
    .await;

    assert_eq!(reply.status, StatusCode::OK);
    let comparison = reply.json();
    let mut keys: Vec<&String> = comparison.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["counts", "exam_id", "exam_on", "previous", "sites", "teeth"]
    );
    assert_eq!(comparison["exam_id"], shown_id);
    assert_eq!(comparison["exam_on"], SERVICE_DAY);
    assert_eq!(
        comparison["previous"],
        json!({ "exam_id": previous_id, "exam_on": COMPARISON_PREVIOUS_DAY })
    );
    assert_eq!(
        comparison["counts"],
        json!({ "sites_eligible": 192, "compared": 1, "deeper": 1, "shallower": 0, "unchanged": 0 })
    );
    assert_eq!(comparison["sites"].as_array().unwrap().len(), 192);
    let expected = [
        (3, "MB", Some(6), "measured", Some(4), "measured", Some(2)),
        (3, "B", Some(5), "measured", None, "under", None),
        (3, "DB", Some(3), "measured", None, "not_recorded", None),
        (3, "L", Some(5), "carried", Some(5), "measured", None),
        (3, "DL", None, "under", Some(6), "measured", None),
        (3, "ML", None, "not_recorded", None, "not_recorded", None),
        (9, "B", Some(7), "measured", None, "tooth_differs", None),
        (10, "B", Some(5), "measured", None, "tooth_absent", None),
    ];
    for (tooth, site, depth, state, previous_depth, previous_state, change) in expected {
        assert_eq!(
            compared_site(&comparison, tooth, site),
            json!({
                "tooth": tooth,
                "site": site,
                "depth_mm": depth,
                "depth_state": state,
                "previous_depth_mm": previous_depth,
                "previous_depth_state": previous_state,
                "change_mm": change,
                "cal_mm": null,
                "previous_cal_mm": null,
                "cal_change_mm": null,
            }),
            "tooth {tooth} {site}"
        );
    }
}

#[tokio::test]
async fn the_comparison_payload_lists_each_tooth_with_its_compared_count_and_mean_change() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_readings_on(
        &office,
        &cookie,
        "oldest",
        "2026-01-12",
        vec![perio_entry_on(8, &["L"], json!({ "depth_mm": 4 }))],
    )
    .await;
    let oldest_id = exam_id_on(&office, "2026-01-12").await;
    let carried = post_command(
        &office,
        &cookie,
        &office.chart_id,
        "carry",
        &carry_command(&office.chart_id, COMPARISON_PREVIOUS_DAY, &oldest_id),
    )
    .await;
    assert_eq!(carried.status, StatusCode::OK, "{}", carried.json());
    record_readings_on(
        &office,
        &cookie,
        "previous",
        COMPARISON_PREVIOUS_DAY,
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 4 })),
            perio_entry_on(3, &["B"], json!({ "depth_mm": 5 })),
            perio_entry_on(3, &["DB"], json!({ "depth_mm": 3 })),
            perio_entry_on(8, &["MB"], json!({ "under_threshold": true })),
            perio_entry_on(30, &["MB"], json!({ "depth_mm": 4 })),
            perio_entry_on(30, &["B"], json!({ "depth_mm": 3 })),
            perio_entry_on(30, &["DB"], json!({ "depth_mm": 3 })),
            perio_entry_on(30, &["DL"], json!({ "depth_mm": 3 })),
        ],
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "shown",
        SERVICE_DAY,
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 6 })),
            perio_entry_on(3, &["B"], json!({ "depth_mm": 4 })),
            perio_entry_on(3, &["DB"], json!({ "depth_mm": 3 })),
            perio_entry_on(3, &["ML"], json!({ "depth_mm": 4 })),
            perio_entry_on(8, &["MB"], json!({ "depth_mm": 5 })),
            perio_entry_on(8, &["L"], json!({ "depth_mm": 6 })),
            perio_entry_on(30, &["MB"], json!({ "depth_mm": 3 })),
            perio_entry_on(30, &["B"], json!({ "depth_mm": 3 })),
            perio_entry_on(30, &["DB"], json!({ "depth_mm": 3 })),
            perio_entry_on(30, &["DL"], json!({ "depth_mm": 3 })),
        ],
    )
    .await;
    let shown_id = exam_id_on(&office, SERVICE_DAY).await;
    let reply = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &shown_id), &cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let comparison = reply.json();
    assert_eq!(
        compared_tooth(&comparison, 3),
        json!({ "tooth": 3, "compared": 3, "mean_change_tenths": 3 })
    );
    assert_eq!(
        compared_tooth(&comparison, 8),
        json!({ "tooth": 8, "compared": 0, "mean_change_tenths": null })
    );
    assert_eq!(
        compared_tooth(&comparison, 30),
        json!({ "tooth": 30, "compared": 4, "mean_change_tenths": -3 })
    );
    let teeth = comparison["teeth"].as_array().unwrap();
    let site_teeth: Vec<u64> = comparison["sites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|site| site["tooth"].as_u64().unwrap())
        .collect();
    let mut distinct = site_teeth.clone();
    distinct.dedup();
    let listed: Vec<u64> = teeth
        .iter()
        .map(|tooth| tooth["tooth"].as_u64().unwrap())
        .collect();
    assert_eq!(listed, distinct);
    for tooth in teeth {
        let number = tooth["tooth"].as_u64().unwrap();
        if number == 3 || number == 8 || number == 30 {
            continue;
        }
        assert_eq!(
            (
                tooth["compared"].as_u64(),
                tooth["mean_change_tenths"].as_i64()
            ),
            (Some(0), None),
            "tooth {number}"
        );
    }
}

#[tokio::test]
async fn the_comparison_of_a_first_exam_has_no_previous_no_sites_and_zero_counts() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let reply = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &exam_id), &cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({
            "exam_id": exam_id,
            "exam_on": SERVICE_DAY,
            "previous": null,
            "counts": { "sites_eligible": 0, "compared": 0, "deeper": 0, "shallower": 0, "unchanged": 0 },
            "sites": [],
            "teeth": [],
        })
    );
}

#[tokio::test]
async fn the_comparison_skips_an_earlier_exam_holding_only_bleeding_and_the_exam_list_still_offers_it_to_carry()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_readings_on(
        &office,
        &cookie,
        "measured",
        "2026-01-12",
        vec![perio_entry_on(3, &["MB"], json!({ "depth_mm": 4 }))],
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "bleeding",
        COMPARISON_PREVIOUS_DAY,
        vec![perio_entry_on(3, &["MB"], json!({ "bleeding": true }))],
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "shown",
        SERVICE_DAY,
        vec![perio_entry_on(3, &["MB"], json!({ "depth_mm": 6 }))],
    )
    .await;
    let measured_id = exam_id_on(&office, "2026-01-12").await;
    let bleeding_id = exam_id_on(&office, COMPARISON_PREVIOUS_DAY).await;
    let shown_id = exam_id_on(&office, SERVICE_DAY).await;

    let comparison = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &shown_id), &cookie),
    )
    .await
    .json();

    assert_eq!(
        comparison["previous"],
        json!({ "exam_id": measured_id, "exam_on": "2026-01-12" })
    );
    assert_eq!(compared_site(&comparison, 3, "MB")["change_mm"], 2);
    let listed = listed_exams(&office, &cookie).await;
    let carry_sources: Vec<&Value> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter(|exam| exam["carry_source"] == true)
        .map(|exam| &exam["id"])
        .collect();
    assert_eq!(carry_sources, [&json!(bleeding_id)]);
}

#[tokio::test]
async fn the_comparison_skips_an_earlier_exam_holding_only_under_marks_and_compares_against_the_exam_with_depths()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    record_readings_on(
        &office,
        &cookie,
        "depths",
        "2026-01-12",
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 4 })),
            perio_entry_on(3, &["B"], json!({ "depth_mm": 5 })),
        ],
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "marks",
        COMPARISON_PREVIOUS_DAY,
        vec![perio_entry_on(
            3,
            &["MB"],
            json!({ "under_threshold": true }),
        )],
    )
    .await;
    record_readings_on(
        &office,
        &cookie,
        "shown",
        SERVICE_DAY,
        vec![
            perio_entry_on(3, &["MB"], json!({ "depth_mm": 6 })),
            perio_entry_on(3, &["B"], json!({ "depth_mm": 3 })),
        ],
    )
    .await;
    let depths_id = exam_id_on(&office, "2026-01-12").await;
    let shown_id = exam_id_on(&office, SERVICE_DAY).await;

    let comparison = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &shown_id), &cookie),
    )
    .await
    .json();

    assert_eq!(
        comparison["previous"],
        json!({ "exam_id": depths_id, "exam_on": "2026-01-12" })
    );
    assert_eq!(compared_site(&comparison, 3, "MB")["change_mm"], 2);
    assert_eq!(compared_site(&comparison, 3, "B")["change_mm"], -2);
    assert_eq!(comparison["counts"]["compared"], 2);
}

#[tokio::test]
async fn the_comparison_of_an_exam_on_another_chart_an_unknown_exam_and_an_unknown_chart_are_the_same_404()
 {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let other = another_chart(&office).await;
    let elsewhere = send(
        &office.app,
        get(&comparison_path(&other, &exam_id), &cookie),
    )
    .await;
    let unknown_exam = send(
        &office.app,
        get(
            &comparison_path(&other, "01JA00000000000000000000FF"),
            &cookie,
        ),
    )
    .await;
    let unknown_chart = send(
        &office.app,
        get(
            &comparison_path("01JA00000000000000000000FE", &exam_id),
            &cookie,
        ),
    )
    .await;
    assert_eq!(elsewhere.status, StatusCode::NOT_FOUND);
    assert_eq!(elsewhere.json()["error"], "not_found");
    assert_eq!(unknown_exam.status, elsewhere.status);
    assert_eq!(unknown_exam.body, elsewhere.body);
    assert_eq!(unknown_chart.status, elsewhere.status);
    assert_eq!(unknown_chart.body, elsewhere.body);
}

#[tokio::test]
async fn the_comparison_needs_chart_view_and_the_denial_and_the_read_are_audited_once_each() {
    let office = office().await;
    let cookie = cookie(&office.app, CLINICIAN).await;
    let exam_id = record_exam_for_staging(&office, &cookie).await;
    let front_desk = self::cookie(&office.app, FRONT_DESK).await;
    let denied = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &exam_id), &front_desk),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json()["error"], "forbidden");
    assert_eq!(
        audits(&office.store, FRONT_DESK, "compare_perio_exam").await,
        vec![(
            "denied".to_string(),
            Some("chart.view".to_string()),
            "perio_exam".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
    let read = send(
        &office.app,
        get(&comparison_path(&office.chart_id, &exam_id), &cookie),
    )
    .await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(
        audits(&office.store, CLINICIAN, "compare_perio_exam").await,
        vec![(
            "success".to_string(),
            None,
            "perio_exam".to_string(),
            Some(office.patient_id.clone()),
        )]
    );
}

const MAY_DENVER_HOURS_WEST: i32 = 6;
const NIGHT_ONE: &str = "2027-05-10";
const NIGHT_TWO: &str = "2027-05-11";
const NIGHT_THREE: &str = "2027-05-12";
const OVERNIGHT_CHAIR: &str = "01JA0000000000000000000A91";
const NIGHT_HYGIENIST: &str = "01JA0000000000000000000A93";
const NIGHT_HYGIENE_TYPE: &str = "01JA0000000000000000000A94";
const OVERNIGHT_TYPE: &str = "01JA0000000000000000000A92";

fn denver_clock(day: &str, time: &str) -> Clock {
    let naive =
        chrono::NaiveDateTime::parse_from_str(&format!("{day}T{time}"), "%Y-%m-%dT%H:%M:%S")
            .unwrap();
    Clock::Fixed(
        FixedOffset::west_opt(MAY_DENVER_HOURS_WEST * 3600)
            .unwrap()
            .from_local_datetime(&naive)
            .single()
            .unwrap(),
    )
}

struct Overnight {
    office: Office,
    visit_id: String,
}

async fn overnight(
    visit: (&str, &str, i64),
    before_midnight: &[FlowStep],
    now: (&str, &str),
) -> Overnight {
    overnight_visit(visit, before_midnight, now, false).await
}

async fn overnight_visit(
    (day, time, minutes): (&str, &str, i64),
    before_midnight: &[FlowStep],
    now: (&str, &str),
    with_exam: bool,
) -> Overnight {
    let codes = fixture().codes;
    let mut db = Db::create_prakari_in_memory(chart_clock()).unwrap();
    db.set_clock(denver_clock(NIGHT_ONE, "21:00:00"));
    let (chart_id, patient_id) = prepare(&db, &codes);
    cover_provider(&db, OFFICE);
    execute!(
        db,
        "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Overnight chair')",
        (OVERNIGHT_CHAIR, OFFICE),
    );
    execute!(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
         VALUES (?1, ?2, 'Emergency', '#336699', 1)",
        (OVERNIGHT_TYPE, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count, chart_effect) \
         VALUES (?1, ?2, 'FX4', 'surface', 1, 'restoration')",
        (RESTORATION, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', 'FX4')",
        [RESTORATION],
    );
    execute!(
        db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PROVIDER],
    );
    execute!(
        db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, 'Hygienist Night', 'hygienist')",
        (NIGHT_HYGIENIST, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) \
         VALUES (?1, ?2, '2020-01-01')",
        (NIGHT_HYGIENIST, OFFICE),
    );
    execute!(
        db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, is_emergency, provider_role, exam_minutes) \
         VALUES (?1, ?2, 'Hygiene emergency', '#336699', 1, 'hygienist', 15)",
        (NIGHT_HYGIENE_TYPE, PRACTICE),
    );
    let (type_id, provider_id, exam_dentist_id) = if with_exam {
        (NIGHT_HYGIENE_TYPE, NIGHT_HYGIENIST, Some(PROVIDER))
    } else {
        (OVERNIGHT_TYPE, PROVIDER, None)
    };
    let visit_id = schedule::book_typed_appointment(
        &db,
        &CommandRequest {
            user_id: CLINICIAN,
            idempotency_key: "overnight",
            request_hash: "overnight",
        },
        &schedule::TypedBooking {
            patient_id: &patient_id,
            office_id: OFFICE,
            appointment_type_id: type_id,
            starts_local: &format!("{day}T{time}"),
            minutes,
            operatory_id: OVERNIGHT_CHAIR,
            provider_id,
            exam_dentist_id,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    db.set_clock(denver_clock(day, time));
    flow_steps(&db, &visit_id, before_midnight);
    db.set_clock(denver_clock(now.0, now.1));
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Overnight {
        office: Office {
            app,
            store,
            chart_id,
            patient_id,
        },
        visit_id,
    }
}

const CROSSING: (&str, &str, i64) = (NIGHT_ONE, "23:40:00", 30);

const THE_FOUR_NIGHT_MOMENTS: [((&str, &str), bool); 4] = [
    ((NIGHT_ONE, "23:59:59"), true),
    ((NIGHT_TWO, "00:10:00"), true),
    ((NIGHT_TWO, "08:00:00"), true),
    ((NIGHT_THREE, "00:00:00"), false),
];

fn post_flow_request(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn the_todays_visit_route_returns_a_visit_across_midnight_until_the_end_day_is_over() {
    for (now, found) in THE_FOUR_NIGHT_MOMENTS {
        let night = overnight(CROSSING, &[], now).await;
        let body = todays_visit_body(&night.office).await;
        if found {
            assert_eq!(body["appointment_id"], json!(night.visit_id), "{now:?}");
        } else {
            assert_eq!(body, Value::Null, "{now:?}");
        }
    }
}

#[tokio::test]
async fn the_todays_visit_route_has_no_visit_after_midnight_for_a_visit_that_ended_exactly_at_midnight()
 {
    let night = overnight((NIGHT_ONE, "23:55:00", 5), &[], (NIGHT_ONE, "23:59:59")).await;
    assert_eq!(
        todays_visit_body(&night.office).await["appointment_id"],
        json!(night.visit_id)
    );
    let after = overnight((NIGHT_ONE, "23:55:00", 5), &[], (NIGHT_TWO, "00:10:00")).await;
    assert_eq!(todays_visit_body(&after.office).await, Value::Null);
}

#[tokio::test]
async fn the_check_out_route_closes_a_visit_seated_before_midnight_and_refuses_it_after_the_end_day()
 {
    for (now, accepted) in THE_FOUR_NIGHT_MOMENTS {
        let night = overnight(CROSSING, &[schedule::seat_patient], now).await;
        let session = cookie(&night.office.app, CLINICIAN).await;
        let reply = send(
            &night.office.app,
            post_flow_request(
                &format!("/api/appointments/{}/check-out", night.visit_id),
                &session,
            ),
        )
        .await;
        if accepted {
            assert_eq!(reply.status, StatusCode::OK, "{now:?} {}", reply.json());
            assert!(reply.json()["event_id"].is_string(), "{now:?}");
        } else {
            assert_eq!(reply.status, StatusCode::CONFLICT, "{now:?}");
            assert_eq!(reply.json()["error"], "appointment_not_today");
            assert_eq!(reply.json()["message"], "That visit is not today.");
        }
    }
}

#[tokio::test]
async fn the_arrive_route_accepts_an_emergency_booked_before_midnight_at_ten_past_midnight() {
    let night = overnight(CROSSING, &[], (NIGHT_TWO, "00:10:00")).await;
    let session = cookie(&night.office.app, CLINICIAN).await;
    let reply = send(
        &night.office.app,
        post_flow_request(
            &format!("/api/appointments/{}/arrive", night.visit_id),
            &session,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
}

#[tokio::test]
async fn a_visit_booked_to_end_before_midnight_but_still_seated_after_it_is_refused_check_out_with_the_not_today_sentence()
 {
    let night = overnight(
        (NIGHT_ONE, "22:00:00", 60),
        &[schedule::seat_patient],
        (NIGHT_TWO, "00:10:00"),
    )
    .await;
    assert_eq!(todays_visit_body(&night.office).await, Value::Null);
    let session = cookie(&night.office.app, CLINICIAN).await;
    let reply = send(
        &night.office.app,
        post_flow_request(
            &format!("/api/appointments/{}/check-out", night.visit_id),
            &session,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "appointment_not_today");
    assert_eq!(reply.json()["message"], "That visit is not today.");
}

#[tokio::test]
async fn the_day_book_offers_the_flow_steps_of_a_visit_across_midnight_exactly_while_the_server_accepts_them()
 {
    for (now, offered) in THE_FOUR_NIGHT_MOMENTS {
        let night = overnight(CROSSING, &[], now).await;
        let session = cookie(&night.office.app, CLINICIAN).await;
        let book = send(
            &night.office.app,
            get(&day_book_path(OFFICE, NIGHT_ONE), &session),
        )
        .await
        .json();
        let flow_steps_offered: Vec<&str> = book["appointments"][0]["allowed_actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|action| action.as_str().unwrap())
            .filter(|action| ["arrive", "seat", "check_out", "no_show"].contains(action))
            .collect();
        let expected: Vec<&str> = if offered {
            vec!["arrive", "seat", "check_out", "no_show"]
        } else {
            Vec::new()
        };
        assert_eq!(flow_steps_offered, expected, "{now:?}");
    }
}

#[tokio::test]
async fn the_second_days_day_book_shows_nothing_for_a_visit_that_started_the_evening_before() {
    let night = overnight(CROSSING, &[], (NIGHT_TWO, "00:10:00")).await;
    let session = cookie(&night.office.app, CLINICIAN).await;
    let book = send(
        &night.office.app,
        get(&day_book_path(OFFICE, NIGHT_TWO), &session),
    )
    .await
    .json();
    assert_eq!(book["appointments"], json!([]));
}

#[tokio::test]
async fn a_completion_dated_the_second_day_with_the_visit_id_links_after_midnight_and_one_dated_the_third_day_does_not()
 {
    for (now, service_day, linked) in [
        ((NIGHT_TWO, "00:10:00"), NIGHT_TWO, true),
        ((NIGHT_TWO, "00:10:00"), NIGHT_ONE, true),
        ((NIGHT_THREE, "00:00:00"), NIGHT_THREE, false),
    ] {
        let night = overnight(CROSSING, &[], now).await;
        let session = cookie(&night.office.app, CLINICIAN).await;
        let mut command = completed_during(&night.visit_id, &night.office.chart_id);
        command["input"]["service_date"] = json!(service_day);
        let reply = post_command(
            &night.office,
            &session,
            &night.office.chart_id,
            "complete",
            &command,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{now:?} {}", reply.json());
        let links = count(&night.office.store, "SELECT COUNT(*) FROM appointment_item").await;
        assert_eq!(links, i64::from(linked), "{now:?} {service_day}");
    }
}

#[tokio::test]
async fn the_day_book_lists_a_hygiene_visit_on_each_day_where_one_of_its_reservations_starts() {
    let night = overnight_visit(
        (NIGHT_ONE, "23:30:00", 60),
        &[],
        (NIGHT_TWO, "00:10:00"),
        true,
    )
    .await;
    let session = cookie(&night.office.app, CLINICIAN).await;
    for day in [NIGHT_ONE, NIGHT_TWO] {
        let book = send(
            &night.office.app,
            get(&day_book_path(OFFICE, day), &session),
        )
        .await
        .json();
        let listed: Vec<&Value> = book["appointments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|card| &card["appointment_id"])
            .collect();
        assert_eq!(listed, [&json!(night.visit_id)], "{day}");
    }
    let plain = overnight((NIGHT_ONE, "23:30:00", 60), &[], (NIGHT_TWO, "00:10:00")).await;
    let session = cookie(&plain.office.app, CLINICIAN).await;
    let book = send(
        &plain.office.app,
        get(&day_book_path(OFFICE, NIGHT_TWO), &session),
    )
    .await
    .json();
    assert_eq!(book["appointments"], json!([]));
}
