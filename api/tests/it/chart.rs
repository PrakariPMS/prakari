use api::app::{AppState, Mode, perio_exam_payload, router};
use api::payload::{
    ChartEntryActionPayload, ChartEntryPayload, ChartStatePayload, ChartStopPayload,
    OpenPlannedItemPayload, ProcedureCodeCatalogPayload,
};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::breakglass::{self, NewBreakglassUse};
use prakari::charges;
use prakari::chart_state::{
    self, ChartEntryRef, ChartEntryStream, EntryId, PlanView, SelectedPlan, Surface,
};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure, RecordedFinding};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandRequest, Reader};
use prakari::dates::{date_text, parse_date};
use prakari::db::{Clock, Db, IdSource};
use prakari::history::{self, AllergyAction, EntryDetails, HistoryAction};
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson, PersonDetails, Sex};
use prakari::perio::{self, NewPerioExam, PerioEntry, PerioSite, ToothRange};
use prakari::plans::{
    self, AppointmentItem, Attachment, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem,
};
use prakari::predeterminations::{self, NewPredetermination};
use prakari::procedure_codes;
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const CLINICIAN: &str = "01JA0000000000000000000010";
const FRONT_DESK: &str = "01JA0000000000000000000011";
const PROVIDER: &str = "01JA0000000000000000000030";
const RESTORATION: &str = "01JA0000000000000000000301";
const CROWN: &str = "01JA0000000000000000000302";
const BEFORE: &str = "2026-11-01";
const PAST_DAY: &str = "2026-11-02";
const NOTE: &str = "patient called about tomorrow's visit";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FE";

struct Reply {
    status: StatusCode,
    set_cookie: Option<String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn session_pair(&self) -> String {
        self.set_cookie
            .as_deref()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }
}

#[derive(Clone)]
struct Charted {
    chart_id: String,
    patient_id: String,
    building_day: String,
    utc_day: String,
    before_id: String,
    building_day_id: String,
    after_id: String,
    plan_version_id: String,
    plan_item_id: String,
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

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn post_empty(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::POST).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap()
}

fn chart_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

fn command<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn tooth<'a>(number: &'a str, surfaces: Option<&'a str>) -> AnatomicalTargetInput<'a> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces,
        region_kind: None,
        region: None,
    }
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

fn charted(db: &Db) -> Charted {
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
    execute!(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'T3001', 'restoration')",
        (RESTORATION, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, 'T3002', 'crown')",
        (CROWN, PRACTICE),
    );
    let person_id = patients::create_person(
        db,
        &command(CLINICIAN, "person"),
        &NewPerson {
            first_name: "Ada",
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &command(CLINICIAN, "patient"),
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
    let building_day = date_text(prakari::local_time::local_today(db, OFFICE).unwrap());
    let utc_day = date_text(db.now_utc().date());
    let before_id = complete(db, &chart_id, "before", "3", BEFORE);
    let building_day_id = complete(db, &chart_id, "today", "14", &building_day);
    let after_id = complete(db, &chart_id, "after", "19", &utc_day);
    let version_id = plans::save_plan_version(
        db,
        &command(CLINICIAN, "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chart_id,
            },
            label: "Crown",
            items: &[PlannedItem {
                procedure_code_id: CROWN,
                phase: 1,
                target: Some(tooth("30", None)),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let plan_item_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let buccal = [PerioSite::Buccal];
    perio::record_perio_exam(
        db,
        &command(CLINICIAN, "perio"),
        &NewPerioExam {
            chart_id: &chart_id,
            exam_on: parse_date(&building_day).unwrap(),
            entries: &[PerioEntry {
                teeth: ToothRange { first: 3, last: 3 },
                sites: &buccal,
                depth_mm: Some(4),
                bleeding: Some(true),
                suppuration: Some(true),
                recession_mm: Some(1),
                fill_empty_only: false,
                under_threshold: false,
                mobility: None,
                furcation: None,
                mgj_mm: None,
                mucogingival_defect: None,
                plaque: None,
                calculus: None,
            }],
        },
    )
    .unwrap();
    execute!(db, "DELETE FROM procedurecode_revision", []);
    Charted {
        chart_id,
        patient_id,
        building_day,
        utc_day,
        before_id,
        building_day_id,
        after_id,
        plan_version_id: version_id,
        plan_item_id,
    }
}

fn seed_edition(db: &Db, code_id: &str) {
    execute!(
        db,
        "INSERT OR IGNORE INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', 'in force')",
        [code_id],
    );
}

fn complete(db: &Db, chart_id: &str, key: &str, tooth_number: &str, on: &str) -> String {
    complete_code(db, chart_id, key, RESTORATION, tooth_number, on)
}

fn complete_code(
    db: &Db,
    chart_id: &str,
    key: &str,
    code_id: &str,
    tooth_number: &str,
    on: &str,
) -> String {
    seed_edition(db, code_id);
    clinical::complete_procedure(
        db,
        &command(CLINICIAN, key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: parse_date(on).unwrap(),
            provider_id: PROVIDER,
            office_id: OFFICE,
            target: tooth(tooth_number, Some("O")),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

async fn office() -> (Router, Store, Charted) {
    let store = Store::spawn(Db::create_prakari_in_memory(chart_clock()).unwrap());
    let charted = store.call(charted).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store, charted)
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

fn state_path(chart_id: &str, query: &str) -> String {
    if query.is_empty() {
        format!("/api/charts/{chart_id}/state")
    } else {
        format!("/api/charts/{chart_id}/state?{query}")
    }
}

fn perio_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio")
}

fn entries_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/entries")
}

fn stops_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/stops")
}

fn plan_version_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/plan-version")
}

fn procedure_codes_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/procedure-codes")
}

fn planned_items_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/planned-items")
}

fn unplanned_chart(db: &Db) -> String {
    let person_id = patients::create_person(
        db,
        &command(CLINICIAN, "unplanned-person"),
        &NewPerson {
            first_name: "Grace",
            last_name: "Hopper",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &command(CLINICIAN, "unplanned-patient"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRACTICE,
            home_office_id: OFFICE,
        },
    )
    .unwrap();
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn shows_procedure(state: &prakari::chart_state::ChartState, procedure_id: &str) -> bool {
    let needle = EntryId::Procedure(procedure_id.to_string());
    state.teeth.iter().any(|tooth| {
        tooth
            .layers
            .iter()
            .chain(tooth.surfaces.iter().flatten())
            .any(|layer| layer.source == needle)
    })
}

fn shows_plan_item(state: &prakari::chart_state::ChartState, item_id: &str) -> bool {
    let needle = EntryId::PlanItem(item_id.to_string());
    state.teeth.iter().any(|tooth| {
        tooth
            .layers
            .iter()
            .chain(tooth.surfaces.iter().flatten())
            .any(|layer| layer.source == needle)
    })
}

async fn direct_state(
    store: &Store,
    user_id: &str,
    chart_id: &str,
    as_of: &str,
    plan: Option<(&str, PlanView)>,
) -> Value {
    let user_id = user_id.to_string();
    let chart_id = chart_id.to_string();
    let as_of = as_of.to_string();
    let plan = plan.map(|(version_id, view)| (version_id.to_string(), view));
    store
        .call(move |db| {
            let selected = plan.as_ref().map(|(version_id, view)| SelectedPlan {
                version_id: version_id.as_str(),
                view: *view,
            });
            let state = chart_state::chart_state(
                db,
                &Reader { user_id: &user_id },
                &chart_id,
                parse_date(&as_of).unwrap(),
                selected,
            )
            .unwrap();
            serde_json::to_value(ChartStatePayload::from(state)).unwrap()
        })
        .await
        .unwrap()
}

async fn direct_entries(store: &Store, user_id: &str, chart_id: &str) -> Value {
    let user_id = user_id.to_string();
    let chart_id = chart_id.to_string();
    store
        .call(move |db| {
            let entries =
                chart_state::chart_entries(db, &Reader { user_id: &user_id }, &chart_id).unwrap();
            serde_json::to_value(
                entries
                    .into_iter()
                    .map(ChartEntryPayload::from)
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        })
        .await
        .unwrap()
}

async fn direct_procedure_codes(store: &Store, user_id: &str, chart_id: &str) -> Value {
    let user_id = user_id.to_string();
    let chart_id = chart_id.to_string();
    store
        .call(move |db| {
            let catalog = procedure_codes::chart_procedure_codes(
                db,
                &Reader { user_id: &user_id },
                &chart_id,
            )
            .unwrap();
            serde_json::to_value(ProcedureCodeCatalogPayload::from(catalog)).unwrap()
        })
        .await
        .unwrap()
}

async fn direct_planned_items(store: &Store, user_id: &str, chart_id: &str) -> Value {
    let user_id = user_id.to_string();
    let chart_id = chart_id.to_string();
    store
        .call(move |db| {
            let items =
                plans::open_planned_items(db, &Reader { user_id: &user_id }, &chart_id).unwrap();
            serde_json::to_value(
                items
                    .into_iter()
                    .map(OpenPlannedItemPayload::from)
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        })
        .await
        .unwrap()
}

async fn direct_stops(store: &Store, user_id: &str, chart_id: &str) -> Value {
    let user_id = user_id.to_string();
    let chart_id = chart_id.to_string();
    store
        .call(move |db| {
            let stops =
                chart_state::chart_stops(db, &Reader { user_id: &user_id }, &chart_id).unwrap();
            serde_json::to_value(
                stops
                    .into_iter()
                    .map(ChartStopPayload::from)
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        })
        .await
        .unwrap()
}

fn tooth_json<'a>(body: &'a Value, designation: &str) -> &'a Value {
    body["teeth"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tooth| tooth["tooth"] == designation)
        .unwrap()
}

fn occlusal_has(body: &Value, designation: &str, procedure_id: &str) -> bool {
    tooth_json(body, designation)["surfaces"]["occlusal_incisal"]
        .to_string()
        .contains(procedure_id)
}

async fn audits(
    store: &Store,
    user_id: &str,
    action: &str,
) -> Vec<(String, Option<String>, String, String, Option<String>)> {
    let user_id = user_id.to_string();
    let action = action.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome, permission, target_table, target_id, patient_id \
                     FROM audit_event WHERE user_id = ?1 AND action = ?2 ORDER BY position",
                )
                .unwrap();
            statement
                .query_map((&user_id, &action), |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

fn header_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/header")
}

#[tokio::test]
async fn chart_header_names_the_patient_and_lists_active_allergies_as_medical_alerts() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let unnumbered = send(&app, get(&header_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(unnumbered.json()["chart_number"], serde_json::Value::Null);
    store
        .call({
            let patient_id = charted.patient_id.clone();
            move |db| {
                db.conn()
                    .execute(
                        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                         VALUES ('practice', 'chart_number', 'AA-0', 'another-patient')",
                        [],
                    )
                    .unwrap();
                for number in ["AL-1", "AA-2"] {
                    db.conn()
                        .execute(
                            "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                             VALUES ('practice', 'chart_number', ?1, ?2)",
                            [number, &patient_id],
                        )
                        .unwrap();
                }
            }
        })
        .await
        .unwrap();
    let clean = send(&app, get(&header_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(clean.status, StatusCode::OK);
    assert_eq!(
        clean.json(),
        json!({
            "patient_id": charted.patient_id,
            "patient_name": "Ada Lovelace",
            "birth_date": null,
            "chart_number": "AL-1",
            "medical_alerts": []
        })
    );
    store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                let record = |key: &str, name: &str| {
                    history::record_allergy(
                        db,
                        &command(CLINICIAN, key),
                        &AllergyAction::Entry(HistoryAction::Record {
                            chart_id: &chart_id,
                            details: EntryDetails {
                                name,
                                detail: None,
                                source: None,
                            },
                        }),
                    )
                    .unwrap()
                };
                record("allergy", "Penicillin");
                let mistaken = record("mistaken-allergy", "Latex");
                history::record_allergy(
                    db,
                    &command(CLINICIAN, "latex-error"),
                    &AllergyAction::Entry(HistoryAction::EnteredInError {
                        id: &mistaken,
                        reason: "wrong patient",
                    }),
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
    let alerted = send(&app, get(&header_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(
        alerted.json(),
        json!({
            "patient_id": charted.patient_id,
            "patient_name": "Ada Lovelace",
            "birth_date": null,
            "chart_number": "AL-1",
            "medical_alerts": ["Penicillin"]
        })
    );
}

#[tokio::test]
async fn chart_header_is_forbidden_without_chart_view_and_unknown_for_a_missing_chart() {
    let (app, _store, charted) = office().await;
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let denied = send(
        &app,
        get(&header_path(&charted.chart_id), Some(&front_desk)),
    )
    .await;
    let unknown = send(&app, get(&header_path(UNKNOWN_CHART), Some(&clinician))).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

fn summary_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/summary")
}

#[tokio::test]
async fn chart_summary_route_returns_every_section_under_the_names_the_ui_types_declare() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let exam_id: String = store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM perio_exam", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    let reply = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({
            "identity": {
                "birth_date": null,
                "preferred_name": null,
                "sex": null,
                "language": null,
                "interpreter_needed": false,
                "provider_of_record": null,
                "responsible_party": null
            },
            "visit": null,
            "visit_withheld": false,
            "coverage": [],
            "money": {
                "balance_cents": 0,
                "patient_due_cents": 0,
                "insurance_pending_cents": 0,
                "write_off_pending_cents": 0,
                "insurance_estimate_cents": 0,
                "write_off_estimate_cents": 0
            },
            "recall": null,
            "next_visit": null,
            "next_visit_withheld": false,
            "perio_exams": [{
                "id": exam_id,
                "exam_on": charted.building_day,
                "worst_depth_mm": 4,
                "worst_site": { "tooth": 3, "site": "B" },
                "worst_cal_mm": 5,
                "worst_cal_site": { "tooth": 3, "site": "B" },
                "bleeding_pct_tenths": 1000,
                "bleeding_sites": 1,
                "plaque_pct_tenths": 0,
                "plaque_sites": 0,
                "calculus_pct_tenths": 0,
                "calculus_sites": 0,
                "sites_assessed": 1,
                "sites_eligible": 192,
                "coverage": "partial",
                "worst_mobility": null,
                "mobility_teeth": [],
                "worst_furcation": null,
                "furcation_sites": [],
                "stage": null,
                "grade": null
            }],
            "plan": {
                "version_id": charted.plan_version_id,
                "items": [{
                    "plan_item_id": charted.plan_item_id,
                    "code": "T3002",
                    "label": "T3002",
                    "phase": 1,
                    "fee_cents": null,
                    "status": "proposed",
                    "decision": null,
                    "estimate": null,
                    "estimate_basis": {
                        "kind": "unknown",
                        "note": "No coverage on file for this date."
                    },
                    "allowed_actions": ["accept", "decline", "refer"],
                    "completed_on": null,
                    "specialist_completed_on": null,
                    "specialist_completed_by": null,
                    "target": "30",
                    "alternative_to": null,
                    "longevity_note": null,
                    "counted": true
                }],
                "fee_cents": 0,
                "phases": [{ "phase": 1, "fee_cents": 0, "target_on": null, "writeoff_cents": null, "insurer_cents": null, "patient_cents": null }],
                "max_note": null,
                "unaccepted_cents": 0
            },
            "lab_cases": [],
            "outgoing_referrals": [],
            "predeterminations": [],
            "predetermination_requests": [],
            "conditions": [],
            "missing_forms_count": 3,
            "perio_maintenance_status": {
                "active_perio": false,
                "recommended_code": null,
                "latest_srp_on": null,
                "maintenance_payable_on": null,
                "wait_weeks": 8,
                "recall_default_months": 6
            }
        })
    );
}

const PHASE_SCALING: &str = "01JA0000000000000000000411";
const PHASE_CROWN: &str = "01JA0000000000000000000412";
const PHASE_IMPLANT: &str = "01JA0000000000000000000413";
const PHASE_UNPRICED: &str = "01JA0000000000000000000414";
const PHASE_SCHEDULE: &str = "01JA0000000000000000000611";

fn insert_phase_code(db: &Db, id: &str, code: &str) {
    execute!(
        db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
        (id, PRACTICE, code),
    );
    seed_edition(db, id);
}

fn insert_phase_fee(db: &Db, code_id: &str, cents: i64) {
    execute!(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, '2020-01-01', ?3)",
        (PHASE_SCHEDULE, code_id, cents),
    );
}

fn phase_region(region: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some(region),
    }
}

fn phase_item(db: &Db, version_id: &str, tooth_or_region: &str) -> String {
    db.conn()
        .query_row(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN anatomical_target target ON target.plan_item_id = item.id \
             WHERE item.version_id = ?1 AND (target.tooth = ?2 OR target.region = ?2)",
            [version_id, tooth_or_region],
            |row| row.get(0),
        )
        .unwrap()
}

fn phased_chart(db: &Db) -> String {
    execute!(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Phased')",
        (PHASE_SCHEDULE, PRACTICE),
    );
    execute!(
        db,
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        (PHASE_SCHEDULE, PRACTICE),
    );
    insert_phase_code(db, PHASE_SCALING, "D4341");
    insert_phase_fee(db, PHASE_SCALING, 24_500);
    insert_phase_code(db, PHASE_CROWN, "D2740");
    insert_phase_fee(db, PHASE_CROWN, 118_000);
    insert_phase_code(db, PHASE_IMPLANT, "D6010");
    insert_phase_fee(db, PHASE_IMPLANT, 269_000);
    insert_phase_code(db, PHASE_UNPRICED, "D9999");
    let chart_id = unplanned_chart(db);
    let scalings =
        ["upper_right", "upper_left", "lower_left", "lower_right"].map(|region| PlannedItem {
            procedure_code_id: PHASE_SCALING,
            phase: 1,
            target: Some(phase_region(region)),
            material: None,
            alloy: None,
        });
    let mut items = vec![PlannedItem {
        procedure_code_id: PHASE_IMPLANT,
        phase: 3,
        target: Some(tooth("30", None)),
        material: None,
        alloy: None,
    }];
    items.extend(scalings);
    items.push(PlannedItem {
        procedure_code_id: PHASE_CROWN,
        phase: 2,
        target: Some(tooth("14", None)),
        material: None,
        alloy: None,
    });
    items.push(PlannedItem {
        procedure_code_id: PHASE_UNPRICED,
        phase: 2,
        target: Some(tooth("15", None)),
        material: None,
        alloy: None,
    });
    let version_id = plans::save_plan_version(
        db,
        &command(CLINICIAN, "phases"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chart_id,
            },
            label: "Phased",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let scaling = phase_item(db, &version_id, "upper_right");
    plans::accept_plan_item(
        db,
        &command(CLINICIAN, "accept-scaling"),
        &scaling,
        &ExpectedFigures::default(),
    )
    .unwrap();
    clinical::complete_procedure(
        db,
        &command(CLINICIAN, "complete-scaling"),
        &CompletedProcedure {
            chart_id: &chart_id,
            procedure_code_id: PHASE_SCALING,
            service_date: parse_date("2026-11-02").unwrap(),
            provider_id: PROVIDER,
            office_id: OFFICE,
            target: phase_region("upper_right"),
            plan_item_id: Some(&scaling),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    plans::decline_plan_item(
        db,
        &command(CLINICIAN, "decline-crown"),
        &phase_item(db, &version_id, "14"),
        Some("finances"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    chart_id
}

#[tokio::test]
async fn the_summary_plan_carries_phase_totals_and_the_case_total() {
    let (app, store, _) = office().await;
    let chart_id = store.call(phased_chart).await.unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&summary_path(&chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let plan = &reply.json()["plan"];
    assert_eq!(plan["fee_cents"], json!(485_000));
    assert_eq!(plan["unaccepted_cents"], json!(460_500));
    assert_eq!(
        plan["phases"],
        json!([
            { "phase": 1, "fee_cents": 98_000, "target_on": null, "writeoff_cents": null, "insurer_cents": null, "patient_cents": null },
            { "phase": 2, "fee_cents": 118_000, "target_on": null, "writeoff_cents": null, "insurer_cents": null, "patient_cents": null },
            { "phase": 3, "fee_cents": 269_000, "target_on": null, "writeoff_cents": null, "insurer_cents": null, "patient_cents": null }
        ])
    );
}

#[derive(Clone, Copy)]
enum Responsible {
    Themselves,
    Another,
}

async fn identity_with(birth_date: &'static str, responsible: Responsible) -> Value {
    let (app, store, charted) = office().await;
    store
        .call({
            let patient_id = charted.patient_id.clone();
            move |db| {
                let own_person: String = db
                    .conn()
                    .query_row(
                        "SELECT person_id FROM patient WHERE id = ?1",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                execute!(
                    db,
                    "UPDATE person SET birth_date = ?1 WHERE id = ?2",
                    (birth_date, &own_person),
                );
                let person_id = match responsible {
                    Responsible::Themselves => own_person,
                    Responsible::Another => patients::create_person(
                        db,
                        &command(CLINICIAN, "grace"),
                        &NewPerson {
                            first_name: "Grace",
                            last_name: "Hopper",
                            birth_date: None,
                            mobile_phone: None,
                            email: None,
                        },
                    )
                    .unwrap(),
                };
                execute!(
                    db,
                    "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                     VALUES ('01JA0000000000000000000801', ?1, ?2, '2020-01-01')",
                    (&patient_id, &person_id),
                );
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()["identity"].clone()
}

#[tokio::test]
async fn an_adult_answering_for_themselves_is_relationship_self_and_not_a_guardian() {
    assert_eq!(
        identity_with("1984-03-08", Responsible::Themselves).await,
        json!({
            "birth_date": "1984-03-08",
            "preferred_name": null,
            "sex": null,
            "language": null,
            "interpreter_needed": false,
            "provider_of_record": null,
            "responsible_party": { "name": "Ada Lovelace", "relationship": "self", "is_guardian": false }
        })
    );
}

#[tokio::test]
async fn another_person_answering_for_a_minor_is_relationship_guardian() {
    assert_eq!(
        identity_with("2015-06-01", Responsible::Another).await,
        json!({
            "birth_date": "2015-06-01",
            "preferred_name": null,
            "sex": null,
            "language": null,
            "interpreter_needed": false,
            "provider_of_record": null,
            "responsible_party": { "name": "Grace Hopper", "relationship": "guardian", "is_guardian": true }
        })
    );
}

#[tokio::test]
async fn another_person_answering_for_an_adult_is_relationship_other_and_not_a_guardian() {
    assert_eq!(
        identity_with("1984-03-08", Responsible::Another).await,
        json!({
            "birth_date": "1984-03-08",
            "preferred_name": null,
            "sex": null,
            "language": null,
            "interpreter_needed": false,
            "provider_of_record": null,
            "responsible_party": { "name": "Grace Hopper", "relationship": "other", "is_guardian": false }
        })
    );
}

#[tokio::test]
async fn the_summary_identity_carries_the_person_fields_and_the_provider_of_record() {
    let (app, store, charted) = office().await;
    store
        .call({
            let patient_id = charted.patient_id.clone();
            move |db| {
                patients::set_person_details(
                    db,
                    &command(CLINICIAN, "details"),
                    &patients::PersonDetails {
                        patient_id: &patient_id,
                        preferred_name: Some("Countess"),
                        sex: Some(patients::Sex::Other),
                        language: Some("fr"),
                        interpreter_needed: true,
                    },
                )
                .unwrap();
                patients::set_provider_of_record(
                    db,
                    &command(CLINICIAN, "provider"),
                    &patient_id,
                    Some(PROVIDER),
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let identity = reply.json()["identity"].clone();
    assert_eq!(identity["preferred_name"], "Countess");
    assert_eq!(identity["sex"], "other");
    assert_eq!(identity["language"], "fr");
    assert_eq!(identity["interpreter_needed"], true);
    assert_eq!(
        identity["provider_of_record"],
        json!({ "id": PROVIDER, "name": "Dr. Grace" })
    );
}

const OPERATORY_ID: &str = "01JA0000000000000000000401";

fn seed_populated_chart(db: &Db, charted: &Charted) -> String {
    execute!(
        db,
        "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Op 1')",
        (OPERATORY_ID, OFFICE),
    );
    execute!(
        db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2026-01-01')",
        (PROVIDER, OFFICE),
    );
    for weekday in 0..7 {
        for (provider, operatory) in [(Some(PROVIDER), None), (None, Some(OPERATORY_ID))] {
            execute!(
                db,
                "INSERT INTO availability_rule \
                 (office_id, provider_id, operatory_id, weekday, start_time, end_time, effective_from) \
                 VALUES (?1, ?2, ?3, ?4, '00:00', '23:00', '2026-01-01')",
                (OFFICE, provider, operatory, weekday),
            );
        }
    }
    execute!(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES ('01JA0000000000000000000501', ?1, 'Crown seat', '#336699')",
        [PRACTICE],
    );
    let book = |key: &str, day: &str, type_id: Option<&str>| {
        let starts = format!("{day}T09:00:00");
        let ends = format!("{day}T10:00:00");
        let range = LocalRange {
            starts_local: Some(&starts),
            ends_local: Some(&ends),
            start_utc_offset: None,
            end_utc_offset: None,
        };
        schedule::book_appointment(
            db,
            &command(FRONT_DESK, key),
            &NewAppointment {
                patient_id: &charted.patient_id,
                office_id: OFFICE,
                visit: range,
                operatory: Some(ResourceSegment {
                    resource_id: OPERATORY_ID,
                    range,
                }),
                dentist: Some(ResourceSegment {
                    resource_id: PROVIDER,
                    range,
                }),
                hygienist: None,
                appointment_type_id: type_id,
            },
        )
        .unwrap()
        .appointment_id
    };
    let today = book(
        "today",
        &charted.building_day,
        Some("01JA0000000000000000000501"),
    );
    let later = book("later", "2026-11-20", None);
    plans::attach_to_appointment(
        db,
        &command(FRONT_DESK, "attach"),
        &Attachment {
            appointment_id: &today,
            item: AppointmentItem::PlanItem(&charted.plan_item_id),
        },
    )
    .unwrap();
    super::common::send_lab_case_to(
        db,
        &command(CLINICIAN, "send-lab-case"),
        &charted.chart_id,
        &charted.plan_item_id,
        Some(&later),
        "Dental Arts",
        NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(),
    )
    .unwrap();
    execute!(
        db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, 6)",
        [PRACTICE],
    );
    execute!(
        db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [RESTORATION],
    );
    history::record_problem(
        db,
        &command(CLINICIAN, "asthma"),
        &HistoryAction::Record {
            chart_id: &charted.chart_id,
            details: EntryDetails {
                name: "Asthma",
                detail: None,
                source: None,
            },
        },
    )
    .unwrap();
    later
}

fn insure_populated(db: &Db, charted: &Charted, plan_terms: [(&str, &str); 2]) {
    execute!(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES ('01JA0000000000000000000210', ?1, 'Delta')",
        [PRACTICE],
    );
    let person_id: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&charted.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    for (index, (ordinal, terms)) in plan_terms.into_iter().enumerate() {
        let plan_id = format!("01JA000000000000000000022{index}");
        let sql = format!(
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, \
             deductible_kind, deductible_cents, annual_max_kind, annual_max_cents) \
             VALUES (?1, ?2, '01JA0000000000000000000210', ?3, {terms})"
        );
        db.conn()
            .execute(&sql, (&plan_id, PRACTICE, format!("Plan {ordinal}")))
            .unwrap();
        execute!(
            db,
            "INSERT INTO coverage \
             (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
             VALUES (?1, ?2, ?3, ?4, 'self', ?5, '2020-01-01')",
            (
                format!("01JA000000000000000000023{index}"),
                &charted.chart_id,
                &plan_id,
                &person_id,
                ordinal
            ),
        );
    }
}

#[tokio::test]
async fn chart_summary_route_populates_visit_coverage_recall_next_visit_lab_cases_and_conditions() {
    let (app, store, charted) = office().await;
    let later = store
        .call({
            let charted = charted.clone();
            move |db| {
                insure_populated(
                    db,
                    &charted,
                    [
                        ("primary", "'amount', 5000, 'amount', 150000"),
                        ("secondary", "'unlimited', NULL, 'unlimited', NULL"),
                    ],
                );
                seed_populated_chart(db, &charted)
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let body = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie)))
        .await
        .json();
    assert_eq!(
        body["visit"],
        json!({
            "starts_local": format!("{}T09:00:00", charted.building_day),
            "ends_local": format!("{}T10:00:00", charted.building_day),
            "operatory": "Op 1",
            "provider": "Dr. Grace",
            "appointment_type": "Crown seat",
            "procedure_codes": ["T3002"],
            "flow": null
        })
    );
    assert_eq!(body["visit_withheld"], json!(false));
    assert_eq!(
        body["coverage"],
        json!([
            {
                "plan_name": "Plan primary",
                "carrier": "Delta",
                "plan_kind": "ppo",
                "monthly_capitation_cents": null,
                "ordinal": "primary",
                "annual_max_kind": "amount",
                "annual_max_cents": 150000,
                "deductible_kind": "amount",
                "deductible_cents": 5000
            },
            {
                "plan_name": "Plan secondary",
                "carrier": "Delta",
                "plan_kind": "ppo",
                "monthly_capitation_cents": null,
                "ordinal": "secondary",
                "annual_max_kind": "unlimited",
                "annual_max_cents": null,
                "deductible_kind": "unlimited",
                "deductible_cents": null
            }
        ])
    );
    assert_eq!(
        body["recall"],
        json!({ "last_trigger_date": charted.utc_day, "due_date": "2027-05-04" })
    );
    assert_eq!(
        body["next_visit"],
        json!({
            "appointment_id": later,
            "office_id": OFFICE,
            "date": "2026-11-20",
            "starts_local": "2026-11-20T09:00:00"
        })
    );
    assert_eq!(body["next_visit_withheld"], json!(false));
    let lab_case_id: String = store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM lab_case", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        body["lab_cases"],
        expected_lab_cases(
            &store,
            &lab_case_id,
            &charted,
            json!("2026-11-20"),
            false,
            Value::Null
        )
        .await
    );
    assert_eq!(
        body["conditions"],
        json!([{ "name": "Asthma", "recorded_on": charted.building_day }])
    );
}

#[tokio::test]
async fn chart_summary_route_reports_withheld_next_visit_and_lab_visit_date_without_schedule_view()
{
    let (app, store, charted) = office().await;
    let chart_only = "01JA0000000000000000000012";
    let lab_case_id: String = store
        .call({
            let charted = charted.clone();
            move |db| {
                seed_populated_chart(db, &charted);
                execute!(
                    db,
                    "INSERT INTO user (id, name) VALUES (?1, 'Chart Only')",
                    [chart_only],
                );
                execute!(
                    db,
                    "INSERT INTO role (id, name) VALUES ('chart-only-role', 'Chart only')",
                    [],
                );
                execute!(
                    db,
                    "INSERT INTO role_permission (role_id, permission) VALUES ('chart-only-role', 'chart.view')",
                    [],
                );
                execute!(
                    db,
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('01JA0000000000000000000099', ?1, 'chart-only-role', '2020-01-01')",
                    [chart_only],
                );
                db.conn()
                    .query_row("SELECT id FROM lab_case", [], |row| row.get(0))
                    .unwrap()
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, chart_only).await;
    let reply = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["visit"], json!(null));
    assert_eq!(body["visit_withheld"], json!(true));
    assert_eq!(body["next_visit"], json!(null));
    assert_eq!(body["next_visit_withheld"], json!(true));
    assert_eq!(
        body["lab_cases"],
        expected_lab_cases(
            &store,
            &lab_case_id,
            &charted,
            json!(null),
            true,
            Value::Null
        )
        .await
    );
}

#[tokio::test]
async fn an_open_break_glass_window_opens_summary_sections_and_todays_visit_json_while_leaving_money_closed()
 {
    let (app, store, charted) = office().await;
    let glass_only = "01JA0000000000000000000019";
    let (later, other_chart, lab_case_id, today_visit_id) = store
        .call({
            let charted = charted.clone();
            move |db| {
                let other_chart = unplanned_chart(db);
                for (id, role) in [
                    ("01JA0000000000000000000701", "accounts_receivable"),
                    ("01JA0000000000000000000702", "production"),
                ] {
                    execute!(
                        db,
                        "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
                        (id, PRACTICE, role),
                    );
                }
                execute!(
                    db,
                    "INSERT INTO fee_schedule (id, practice_id, name) \
                     VALUES ('01JA0000000000000000000601', ?1, 'Practice')",
                    [PRACTICE],
                );
                execute!(
                    db,
                    "UPDATE practice SET default_fee_schedule_id = '01JA0000000000000000000601' WHERE id = ?1",
                    [PRACTICE],
                );
                execute!(
                    db,
                    "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                     VALUES ('01JA0000000000000000000601', ?1, '2020-01-01', 100000)",
                    [CROWN],
                );
                execute!(
                    db,
                    "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                     VALUES ('01JA0000000000000000000601', ?1, '2020-01-01', 20000)",
                    [RESTORATION],
                );
                execute!(
                    db,
                    "INSERT INTO fee_schedule (id, practice_id, name) \
                     VALUES ('01JA0000000000000000000602', ?1, 'Allowed')",
                    [PRACTICE],
                );
                execute!(
                    db,
                    "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                     VALUES ('01JA0000000000000000000602', ?1, '2020-01-01', 80000)",
                    [CROWN],
                );
                execute!(
                    db,
                    "INSERT INTO carrier (id, practice_id, name) VALUES ('01JA0000000000000000000210', ?1, 'Delta')",
                    [PRACTICE],
                );
                let person_id: String = db
                    .conn()
                    .query_row(
                        "SELECT person_id FROM patient WHERE id = ?1",
                        [&charted.patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                execute!(
                    db,
                    "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                     VALUES ('01JA0000000000000000000802', ?1, ?2, '2020-01-01')",
                    (&charted.patient_id, &person_id),
                );
                execute!(
                    db,
                    "UPDATE person SET birth_date = '1984-03-08' WHERE id = ?1",
                    [&person_id],
                );
                patients::set_person_details(
                    db,
                    &command(CLINICIAN, "glass-details"),
                    &PersonDetails {
                        patient_id: &charted.patient_id,
                        preferred_name: Some("Lady Ada"),
                        sex: Some(Sex::Female),
                        language: Some("en"),
                        interpreter_needed: true,
                    },
                )
                .unwrap();
                patients::set_provider_of_record(
                    db,
                    &command(CLINICIAN, "glass-por"),
                    &charted.patient_id,
                    Some(PROVIDER),
                )
                .unwrap();
                execute!(
                    db,
                    "INSERT INTO insurance_plan \
                     (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
                      deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
                      annual_max_kind, annual_max_cents) \
                     VALUES ('01JA0000000000000000000220', ?1, '01JA0000000000000000000210', \
                             'Delta PPO', '01JA0000000000000000000602', \
                             'amount', 5000, 'percent', 80, 'amount', 150000)",
                    [PRACTICE],
                );
                execute!(
                    db,
                    "INSERT INTO coverage \
                     (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
                     VALUES ('01JA0000000000000000000230', ?1, '01JA0000000000000000000220', ?2, 'self', 'primary', '2020-01-01')",
                    (&charted.chart_id, &person_id),
                );
                let later = seed_populated_chart(db, &charted);
                let today_visit_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM appointment WHERE chart_id = ?1 AND id <> ?2",
                        (&charted.chart_id, &later),
                        |row| row.get(0),
                    )
                    .unwrap();
                let lab_case_id: String = db
                    .conn()
                    .query_row("SELECT id FROM lab_case", [], |row| row.get(0))
                    .unwrap();
                predeterminations::record_predetermination(
                    db,
                    &command(CLINICIAN, "glass-predet"),
                    &NewPredetermination {
                        patient_id: &charted.patient_id,
                        coverage_id: "01JA0000000000000000000230",
                        number: "PD-77",
                        approved_cents: 60_000,
                        expires_on: NaiveDate::from_ymd_opt(2027, 5, 11).unwrap(),
                        plan_item_ids: &[charted.plan_item_id.as_str()],
                    },
                )
                .unwrap();
                charges::post_charge(
                    db,
                    &command(FRONT_DESK, "glass-charge"),
                    &charted.building_day_id,
                )
                .unwrap();
                execute!(
                    db,
                    "INSERT INTO user (id, name) VALUES (?1, 'Glass Only')",
                    [glass_only],
                );
                execute!(
                    db,
                    "INSERT INTO role (id, name) VALUES ('api-glass-only', 'Glass only')",
                    [],
                );
                execute!(
                    db,
                    "INSERT INTO role_permission (role_id, permission) \
                     VALUES ('api-glass-only', 'breakglass.use')",
                    [],
                );
                execute!(
                    db,
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('01JA0000000000000000000098', ?1, 'api-glass-only', '2020-01-01')",
                    [glass_only],
                );
                (later, other_chart, lab_case_id, today_visit_id)
            }
        })
        .await
        .unwrap();
    let glass_cookie = cookie(&app, glass_only).await;
    let today_path = format!("/api/charts/{}/today-visit", charted.chart_id);
    let other_today_path = format!("/api/charts/{other_chart}/today-visit");
    assert_eq!(
        send(
            &app,
            get(&summary_path(&charted.chart_id), Some(&glass_cookie))
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, get(&today_path, Some(&glass_cookie)))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    store
        .call({
            let patient_id = charted.patient_id.clone();
            move |db| {
                breakglass::open_breakglass(
                    db,
                    &command(glass_only, "api-glass"),
                    &NewBreakglassUse {
                        patient_id: &patient_id,
                        reason_code: "patient_on_phone",
                        note: NOTE,
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap();
    let summary_reply = send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&glass_cookie)),
    )
    .await;
    assert_eq!(summary_reply.status, StatusCode::OK);
    let body = summary_reply.json();
    assert_eq!(body["identity"]["birth_date"], json!("1984-03-08"));
    assert_eq!(body["identity"]["preferred_name"], json!("Lady Ada"));
    assert_eq!(body["identity"]["sex"], json!("female"));
    assert_eq!(body["identity"]["language"], json!("en"));
    assert_eq!(body["identity"]["interpreter_needed"], json!(true));
    assert_eq!(
        body["identity"]["provider_of_record"],
        json!({ "id": PROVIDER, "name": "Dr. Grace" })
    );
    assert_eq!(
        body["visit"],
        json!({
            "starts_local": format!("{}T09:00:00", charted.building_day),
            "ends_local": format!("{}T10:00:00", charted.building_day),
            "operatory": "Op 1",
            "provider": "Dr. Grace",
            "appointment_type": "Crown seat",
            "procedure_codes": ["T3002"],
            "flow": null
        })
    );
    assert_eq!(body["visit_withheld"], json!(false));
    assert_eq!(
        body["coverage"],
        json!([{
            "plan_name": "Delta PPO",
            "carrier": "Delta",
            "plan_kind": "ppo",
            "monthly_capitation_cents": null,
            "ordinal": "primary",
            "annual_max_kind": "amount",
            "annual_max_cents": 150000,
            "deductible_kind": "amount",
            "deductible_cents": 5000
        }])
    );
    assert_eq!(body["money"], json!(null));
    assert_eq!(
        body["recall"],
        json!({ "last_trigger_date": charted.utc_day, "due_date": "2027-05-04" })
    );
    assert_eq!(
        body["next_visit"],
        json!({
            "appointment_id": later,
            "office_id": OFFICE,
            "date": "2026-11-20",
            "starts_local": "2026-11-20T09:00:00"
        })
    );
    assert_eq!(body["next_visit_withheld"], json!(false));
    assert_eq!(
        body["lab_cases"],
        expected_lab_cases(
            &store,
            &lab_case_id,
            &charted,
            json!("2026-11-20"),
            false,
            json!(100_000)
        )
        .await
    );
    assert_eq!(
        body["plan"]["items"][0]["estimate"],
        json!({
            "writeoff_cents": 20000,
            "insurer_cents": 60000,
            "patient_cents": 20000
        })
    );
    assert_eq!(
        body["plan"]["items"][0]["estimate_basis"]["kind"],
        json!("estimate")
    );
    assert_eq!(body["predeterminations"].as_array().unwrap().len(), 1);
    assert_eq!(body["predeterminations"][0]["number"], json!("PD-77"));
    assert_eq!(body["predeterminations"][0]["approved_cents"], json!(60000));
    assert_eq!(
        body["predeterminations"][0]["plan_item_ids"],
        json!([charted.plan_item_id])
    );

    let today_reply = send(&app, get(&today_path, Some(&glass_cookie))).await;
    assert_eq!(today_reply.status, StatusCode::OK);
    let today_body = today_reply.json();
    assert_eq!(today_body["appointment_id"], json!(today_visit_id));
    assert_eq!(today_body["office_id"], json!(OFFICE));
    assert_eq!(today_body["chart_id"], json!(charted.chart_id));
    assert_eq!(
        send(&app, get(&other_today_path, Some(&glass_cookie)))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn chart_state_route_names_the_completed_procedure_of_each_history_kind_as_of_the_day() {
    let (app, store, charted) = office().await;
    const CLEANING: &str = "01JA0000000000000000000474";
    store
        .call({
            let chart_id = charted.chart_id.clone();
            let building_day = charted.building_day.clone();
            move |db| {
                execute!(
                    db,
                    "INSERT INTO procedurecode (id, practice_id, code, history_kind) \
                     VALUES (?1, ?2, 'T9100', 'prophy')",
                    (CLEANING, PRACTICE),
                );
                complete_code(db, &chart_id, "early-cleaning", CLEANING, "8", "2026-10-01");
                complete_code(db, &chart_id, "late-cleaning", CLEANING, "9", &building_day);
                execute!(
                    db,
                    "UPDATE procedurecode_revision SET description = 'Adult cleaning' \
                     WHERE procedure_code_id = ?1",
                    [CLEANING],
                );
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let earlier = json!([{
        "kind": "prophy",
        "service_date": "2026-10-01",
        "code": "T9100",
        "description": "Adult cleaning"
    }]);
    let later = json!([{
        "kind": "prophy",
        "service_date": charted.building_day,
        "code": "T9100",
        "description": "Adult cleaning"
    }]);
    let before = send(
        &app,
        get(
            &state_path(&charted.chart_id, "as_of=2026-10-15"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(before.json()["history_dates"], earlier);
    let after = send(
        &app,
        get(
            &state_path(&charted.chart_id, &format!("as_of={}", charted.utc_day)),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(after.status, StatusCode::OK);
    assert_eq!(after.json()["history_dates"], later);
    assert_eq!(
        send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie)),)
            .await
            .json()["history_dates"],
        later
    );
    assert_eq!(
        send(
            &app,
            get(
                &state_path(
                    &charted.chart_id,
                    &format!(
                        "plan_version_id={}&plan_view=current",
                        charted.plan_version_id
                    ),
                ),
                Some(&cookie),
            ),
        )
        .await
        .json()["history_dates"],
        later
    );
    let summary = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie)))
        .await
        .json();
    assert!(summary.get("history_dates").is_none());
}

fn predetermination_request(path: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn post_predetermination_records_it_and_the_summary_lists_it_with_the_exact_fields() {
    let (app, store, charted) = office().await;
    store
        .call({
            let charted = charted.clone();
            move |db| {
                insure_populated(
                    db,
                    &charted,
                    [
                        ("primary", "'amount', 5000, 'amount', 150000"),
                        ("secondary", "'unlimited', NULL, 'unlimited', NULL"),
                    ],
                )
            }
        })
        .await
        .unwrap();
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let path = format!("/api/patients/{}/predeterminations", charted.patient_id);
    let body = |key: &str, number: &str| {
        json!({
            "idempotency_key": key,
            "coverage_id": "01JA0000000000000000000230",
            "plan_item_ids": [charted.plan_item_id],
            "number": number,
            "approved_cents": 94400,
            "expires_on": "2026-11-02",
        })
    };
    let refused = send(
        &app,
        predetermination_request(&path, &front_desk, body("blank", " ")),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(
        refused.json(),
        json!({
            "error": "predetermination_number_missing",
            "message": "Enter the number the carrier gave this predetermination."
        })
    );
    let recorded = send(
        &app,
        predetermination_request(&path, &front_desk, body("ok", "123456")),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let id = recorded.json()["predetermination_id"]
        .as_str()
        .unwrap()
        .to_string();
    let summary = send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&clinician)),
    )
    .await
    .json();
    assert_eq!(
        summary["predeterminations"],
        json!([{
            "id": id,
            "number": "123456",
            "plan_name": "Plan primary",
            "approved_cents": 94400,
            "patient_portion_cents": null,
            "expires_on": "2026-11-02",
            "expired": true,
            "plan_item_ids": [charted.plan_item_id],
            "items": [{
                "plan_item_id": charted.plan_item_id,
                "approved_cents": null,
                "patient_portion_cents": null,
                "coinsurance_pct": null,
                "reduction_reason": null,
                "reduced": false
            }]
        }])
    );
}

#[tokio::test]
async fn posting_a_predetermination_request_stores_it_and_the_chart_summary_lists_it() {
    let root = std::env::temp_dir().join(format!("prakari-api-predet-req-{}", std::process::id()));
    let mut db = Db::create_prakari_in_memory(chart_clock()).unwrap();
    db.set_share_root(root.clone());
    let charted = charted(&db);
    insure_populated(
        &db,
        &charted,
        [
            ("primary", "'amount', 5000, 'amount', 150000"),
            ("secondary", "'unlimited', NULL, 'unlimited', NULL"),
        ],
    );
    execute!(
        &db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
        (PHASE_SCHEDULE, PRACTICE),
    );
    execute!(
        &db,
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        (PHASE_SCHEDULE, PRACTICE),
    );
    insert_phase_fee(&db, CROWN, 148_500);
    let relative = format!("{}/pa14.png", charted.chart_id);
    let full = root.join(&relative);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, b"pa14").unwrap();
    let doc_id = prakari::documents::register_document(
        &db,
        &command(CLINICIAN, "api-predet-doc"),
        &prakari::documents::NewDocument {
            chart_id: &charted.chart_id,
            relative_path: &relative,
            kind: prakari::documents::DocumentKind::Radiograph,
            teeth: &["30"],
            procedure_id: None,
            provider_id: None,
            acquired_on: parse_date(&charted.building_day),
        },
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let store = Store::spawn(db);
    let app = router(AppState::new(store, Mode::Demo), None);
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let path = format!(
        "/api/patients/{}/predetermination-requests",
        charted.patient_id
    );
    let stray = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "stray",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "document_ids": [doc_id],
                "narrative": "Crown needed for fracture.",
                "extra": 1,
            }),
        ),
    )
    .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);

    let payload = json!({
        "idempotency_key": "req-ok",
        "coverage_id": "01JA0000000000000000000230",
        "plan_item_ids": [charted.plan_item_id],
        "document_ids": [doc_id],
        "narrative": "  Crown needed for fracture on tooth 30.  ",
    });
    let recorded = send(
        &app,
        predetermination_request(&path, &front_desk, payload.clone()),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    let id = recorded.json()["request_id"].as_str().unwrap().to_string();

    let replayed = send(&app, predetermination_request(&path, &front_desk, payload)).await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), json!({ "request_id": id }));

    let summary = send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&clinician)),
    )
    .await
    .json();
    assert_eq!(
        summary["predetermination_requests"],
        json!([{
            "id": id,
            "carrier": "Delta",
            "plan_name": "Plan primary",
            "sent_on": charted.building_day,
            "submitted_cents": 148_500,
            "days_outstanding": 0,
            "plan_item_ids": [charted.plan_item_id],
            "document_count": 1,
        }])
    );
}

#[tokio::test]
async fn posting_a_predetermination_request_returns_each_new_refusal_code_and_exact_sentence() {
    let (app, store, charted) = office().await;
    store
        .call({
            let charted = charted.clone();
            move |db| {
                insure_populated(
                    db,
                    &charted,
                    [
                        ("primary", "'amount', 5000, 'amount', 150000"),
                        ("secondary", "'unlimited', NULL, 'unlimited', NULL"),
                    ],
                );
            }
        })
        .await
        .unwrap();
    let front_desk = cookie(&app, FRONT_DESK).await;
    let path = format!(
        "/api/patients/{}/predetermination-requests",
        charted.patient_id
    );

    let blank = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "blank",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "document_ids": [],
                "narrative": "   ",
            }),
        ),
    )
    .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(
        blank.json(),
        json!({
            "error": "predetermination_narrative_missing",
            "message": "Write the narrative that goes with the request."
        })
    );

    let no_fee = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "no-fee",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "document_ids": [],
                "narrative": "Fractured cusp.",
            }),
        ),
    )
    .await;
    assert_eq!(no_fee.status, StatusCode::CONFLICT);
    assert_eq!(
        no_fee.json(),
        json!({
            "error": "predetermination_item_no_fee",
            "message": "A plan item with no fee cannot be sent for predetermination. Set its fee first."
        })
    );

    store
        .call(move |db| {
            execute!(
                db,
                "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
                (PHASE_SCHEDULE, PRACTICE),
            );
            execute!(
                db,
                "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
                (PHASE_SCHEDULE, PRACTICE),
            );
            insert_phase_fee(db, CROWN, 148_500);
        })
        .await
        .unwrap();

    let unknown_doc = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "bad-doc",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "document_ids": ["01JA00000000000000000000FF"],
                "narrative": "Fractured cusp.",
            }),
        ),
    )
    .await;
    assert_eq!(unknown_doc.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_doc.json(), json!({ "error": "unknown_document" }));
}

#[tokio::test]
async fn chart_summary_route_reads_undeclared_plan_terms_as_unknown() {
    let (app, store, charted) = office().await;
    store
        .call({
            let charted = charted.clone();
            move |db| {
                insure_populated(
                    db,
                    &charted,
                    [
                        ("primary", "'unknown', NULL, 'unlimited', NULL"),
                        ("secondary", "'unlimited', NULL, 'unknown', NULL"),
                    ],
                );
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let body = send(&app, get(&summary_path(&charted.chart_id), Some(&cookie)))
        .await
        .json();
    let kinds: Vec<(&str, &str)> = body["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["annual_max_kind"].as_str().unwrap(),
                row["deductible_kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(kinds, [("unlimited", "unknown"), ("unknown", "unlimited")]);
}

#[tokio::test]
async fn chart_summary_is_forbidden_without_chart_view_unknown_for_a_missing_chart_and_audited_once_per_read()
 {
    let (app, store, charted) = office().await;
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let denied = send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&front_desk)),
    )
    .await;
    let unknown = send(&app, get(&summary_path(UNKNOWN_CHART), Some(&clinician))).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let opened = || {
        store.call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE action = 'chart_summary' AND outcome = 'success'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
        })
    };
    assert_eq!(opened().await.unwrap(), 0);
    send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(opened().await.unwrap(), 1);
}

#[tokio::test]
async fn chart_state_route_returns_the_core_projection() {
    let (app, store, charted) = office().await;
    assert_ne!(charted.building_day, charted.utc_day);
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let direct = store
        .call({
            let chart_id = charted.chart_id.clone();
            let building_day = charted.building_day.clone();
            let building_day_id = charted.building_day_id.clone();
            move |db| {
                let state = chart_state::chart_state(
                    db,
                    &Reader { user_id: CLINICIAN },
                    &chart_id,
                    parse_date(&building_day).unwrap(),
                    None,
                )
                .unwrap();
                let occlusal = state
                    .tooth("14")
                    .unwrap()
                    .surface(Surface::OcclusalIncisal)
                    .iter()
                    .any(|layer| layer.source == EntryId::Procedure(building_day_id.clone()));
                (
                    occlusal,
                    serde_json::to_value(ChartStatePayload::from(state)).unwrap(),
                )
            }
        })
        .await
        .unwrap();
    assert!(direct.0);
    assert_eq!(body, direct.1);
    assert_eq!(body["as_of"], charted.building_day);
    assert!(occlusal_has(&body, "14", &charted.building_day_id));
    assert!(body.to_string().contains(&charted.before_id));
    assert!(!body.to_string().contains(&charted.after_id));
}

#[tokio::test]
async fn chart_state_region_layer_names_its_procedure_by_catalog_description() {
    let (app, store, charted) = office().await;
    let chart_id = charted.chart_id.clone();
    let day = charted.building_day.clone();
    store
        .call(move |db| {
            seed_edition(db, RESTORATION);
            clinical::complete_procedure(
                db,
                &command(CLINICIAN, "quadrant-work"),
                &CompletedProcedure {
                    chart_id: &chart_id,
                    procedure_code_id: RESTORATION,
                    service_date: parse_date(&day).unwrap(),
                    provider_id: PROVIDER,
                    office_id: OFFICE,
                    target: AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: None,
                        surfaces: None,
                        region_kind: Some("quadrant"),
                        region: Some("upper_right"),
                    },
                    plan_item_id: None,
                    material: None,
                    alloy: None,
                    missing_tooth_override: None,
                    appointment_id: None,
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let region = body["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|region| region["region"] == "upper_right")
        .unwrap();
    let subject = &region["layers"][0]["subject"];
    assert_eq!(subject["kind"], "procedure_code");
    assert_eq!(subject["description"], "in force");
    assert_ne!(subject["code"], subject["description"]);
}

#[tokio::test]
async fn chart_state_as_of_a_past_day_omits_entries_dated_after_it() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(
        &app,
        get(
            &state_path(&charted.chart_id, &format!("as_of={PAST_DAY}")),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(
        body,
        direct_state(&store, CLINICIAN, &charted.chart_id, PAST_DAY, None).await
    );
    assert_eq!(body["as_of"], PAST_DAY);
    assert!(body.to_string().contains(&charted.before_id));
    assert!(!body.to_string().contains(&charted.building_day_id));
    assert!(!body.to_string().contains(&charted.after_id));
    let on_building_day = direct_state(
        &store,
        CLINICIAN,
        &charted.chart_id,
        &charted.building_day,
        None,
    )
    .await;
    assert!(
        on_building_day
            .to_string()
            .contains(&charted.building_day_id)
    );
}

#[tokio::test]
async fn a_misspelt_chart_state_parameter_is_refused_instead_of_returning_the_current_state() {
    let (app, _store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    for misspelt in [
        format!("asof={PAST_DAY}"),
        format!("as_of={PAST_DAY}&plan_views=current"),
    ] {
        let reply = send(
            &app,
            get(&state_path(&charted.chart_id, &misspelt), Some(&cookie)),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{misspelt}");
        assert_eq!(
            reply.json(),
            json!({ "error": "malformed_body" }),
            "{misspelt}"
        );
    }
}

#[tokio::test]
async fn perio_route_returns_the_current_exam() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(&app, get(&perio_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let direct = store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                let exam = perio::current_perio_exam(db, &Reader { user_id: CLINICIAN }, &chart_id)
                    .unwrap()
                    .unwrap();
                serde_json::to_value(perio_exam_payload(exam)).unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(body, direct);
    assert_eq!(body["chart_id"], charted.chart_id);
    assert_eq!(body["exam_on"], charted.building_day);
    assert_eq!(body["sites"][0]["tooth"], 3);
    assert_eq!(body["sites"][0]["site"], "B");
    assert_eq!(body["sites"][0]["depth_mm"], 4);
    assert_eq!(body["sites"][0]["bleeding"], true);
    assert_eq!(body["sites"][0]["suppuration"], true);
    assert_eq!(body["sites"][0]["recession_mm"], 1);
    assert_eq!(body["sites"][0]["cal_mm"], 5);
}

#[tokio::test]
async fn perio_routes_carry_each_exams_own_absent_teeth_and_hold_a_negative_cal_as_inconsistent() {
    let (app, store, charted) = office().await;
    let early_exam = store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                for (finding_type, number) in [("existing_pontic", "2"), ("missing", "30")] {
                    clinical::record_finding(
                        db,
                        &command(CLINICIAN, &format!("{finding_type}-{number}")),
                        &RecordedFinding {
                            chart_id: &chart_id,
                            finding_type,
                            observed_on: parse_date("2000-01-01").unwrap(),
                            target: Some(tooth(number, None)),
                            material: None,
                            alloy: None,
                            label: None,
                            missing_reason: None,
                            missing_tooth_override: None,
                        },
                    )
                    .unwrap();
                }
                perio::record_perio_exam(
                    db,
                    &command(CLINICIAN, "early-exam"),
                    &NewPerioExam {
                        chart_id: &chart_id,
                        exam_on: parse_date("1999-06-01").unwrap(),
                        entries: &[
                            PerioEntry {
                                teeth: ToothRange { first: 5, last: 5 },
                                sites: &[PerioSite::Buccal],
                                depth_mm: Some(1),
                                bleeding: None,
                                suppuration: None,
                                recession_mm: Some(-2),
                                fill_empty_only: false,
                                under_threshold: false,
                                mobility: None,
                                furcation: None,
                                mgj_mm: None,
                                mucogingival_defect: None,
                                plaque: None,
                                calculus: None,
                            },
                            PerioEntry {
                                teeth: ToothRange { first: 5, last: 5 },
                                sites: &[PerioSite::Lingual],
                                depth_mm: Some(3),
                                bleeding: None,
                                suppuration: None,
                                recession_mm: Some(2),
                                fill_empty_only: false,
                                under_threshold: false,
                                mobility: None,
                                furcation: None,
                                mgj_mm: None,
                                mucogingival_defect: None,
                                plaque: None,
                                calculus: None,
                            },
                        ],
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let early = send(
        &app,
        get(
            &past_exam_path(&charted.chart_id, &early_exam),
            Some(&cookie),
        ),
    )
    .await
    .json();
    assert_eq!(early["absent_teeth"], json!([]));
    let site = |body: &Value, name: &str| {
        body["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|site| site["site"] == name)
            .unwrap()
            .clone()
    };
    let inconsistent = site(&early, "B");
    assert_eq!(inconsistent["depth_mm"], 1);
    assert_eq!(inconsistent["recession_mm"], -2);
    assert_eq!(inconsistent["cal_mm"], Value::Null);
    assert_eq!(inconsistent["cal_inconsistent"], true);
    let consistent = site(&early, "L");
    assert_eq!(consistent["cal_mm"], 5);
    assert_eq!(consistent["cal_inconsistent"], false);
    let current = send(&app, get(&perio_path(&charted.chart_id), Some(&cookie)))
        .await
        .json();
    assert_eq!(current["absent_teeth"], json!([2, 30]));
}

#[tokio::test]
async fn perio_routes_carry_an_under_threshold_site_with_no_depth_and_no_cal() {
    let (app, store, charted) = office().await;
    let exam_id = store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                perio::record_perio_exam(
                    db,
                    &command(CLINICIAN, "under-exam"),
                    &NewPerioExam {
                        chart_id: &chart_id,
                        exam_on: parse_date("1999-06-01").unwrap(),
                        entries: &[PerioEntry {
                            teeth: ToothRange { first: 5, last: 5 },
                            sites: &[PerioSite::Buccal],
                            depth_mm: None,
                            bleeding: None,
                            suppuration: None,
                            recession_mm: Some(2),
                            fill_empty_only: false,
                            under_threshold: true,
                            mobility: None,
                            furcation: None,
                            mgj_mm: None,
                            mucogingival_defect: None,
                            plaque: None,
                            calculus: None,
                        }],
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;

    let body = send(
        &app,
        get(&past_exam_path(&charted.chart_id, &exam_id), Some(&cookie)),
    )
    .await
    .json();

    let site = &body["sites"][0];
    assert_eq!(site["under_threshold"], true);
    assert_eq!(site["depth_mm"], Value::Null);
    assert_eq!(site["recession_mm"], 2);
    assert_eq!(site["cal_mm"], Value::Null);
    assert_eq!(site["cal_inconsistent"], false);
    let rows = send(
        &app,
        get(&exams_path(&charted.chart_id, "1999-06-01"), Some(&cookie)),
    )
    .await
    .json();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == exam_id.as_str())
        .unwrap();
    assert_eq!(row["sites_assessed"], 1);
}

fn exams_path(chart_id: &str, on: &str) -> String {
    format!("/api/charts/{chart_id}/perio/exams?on={on}")
}

fn past_exam_path(chart_id: &str, exam_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio/exams/{exam_id}")
}

fn perio_print_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/perio/print")
}

async fn record_readings_on(store: &Store, chart_id: &str, key: &str, exam_on: &str) -> String {
    store
        .call({
            let chart_id = chart_id.to_string();
            let key = key.to_string();
            let exam_on = exam_on.to_string();
            move |db| {
                perio::record_perio_readings(
                    db,
                    &command(CLINICIAN, &key),
                    &NewPerioExam {
                        chart_id: &chart_id,
                        exam_on: parse_date(&exam_on).unwrap(),
                        entries: &[
                            PerioEntry {
                                teeth: ToothRange { first: 5, last: 6 },
                                sites: &[PerioSite::Lingual],
                                depth_mm: Some(2),
                                bleeding: None,
                                suppuration: None,
                                recession_mm: None,
                                fill_empty_only: false,
                                under_threshold: false,
                                mobility: None,
                                furcation: None,
                                mgj_mm: None,
                                mucogingival_defect: None,
                                plaque: None,
                                calculus: None,
                            },
                            PerioEntry {
                                teeth: ToothRange { first: 7, last: 7 },
                                sites: &[PerioSite::Buccal],
                                depth_mm: None,
                                bleeding: None,
                                suppuration: None,
                                recession_mm: Some(1),
                                fill_empty_only: false,
                                under_threshold: false,
                                mobility: None,
                                furcation: None,
                                mgj_mm: None,
                                mucogingival_defect: None,
                                plaque: None,
                                calculus: None,
                            },
                        ],
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn perio_exams_route_lists_newest_first_and_marks_the_exam_that_takes_readings() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let past = record_readings_on(&store, &charted.chart_id, "past", "2026-10-01").await;

    let reply = send(
        &app,
        get(
            &exams_path(&charted.chart_id, &charted.building_day),
            Some(&cookie),
        ),
    )
    .await;

    assert_eq!(reply.status, StatusCode::OK);
    let rows = reply.json();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["exam_on"], charted.building_day);
    assert_eq!(rows[0]["status"], "recorded");
    assert_eq!(rows[0]["site_count"], 1);
    assert_eq!(rows[0]["sites_assessed"], 1);
    assert_eq!(rows[0]["sites_eligible"], 192);
    assert_eq!(rows[0]["coverage"], "partial");
    assert_eq!(rows[0]["takes_readings"], true);
    assert_eq!(rows[1]["id"], past);
    assert_eq!(rows[1]["exam_on"], "2026-10-01");
    assert_eq!(rows[1]["site_count"], 3);
    assert_eq!(rows[1]["sites_assessed"], 2);
    assert_eq!(rows[1]["sites_eligible"], 192);
    assert_eq!(rows[1]["coverage"], "partial");
    assert_eq!(rows[1]["takes_readings"], false);
}

#[tokio::test]
async fn perio_exams_route_refuses_a_malformed_day() {
    let (app, _, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(
        &app,
        get(&exams_path(&charted.chart_id, "yesterday"), Some(&cookie)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "invalid_date");
}

#[tokio::test]
async fn past_exam_route_returns_that_exam_with_its_sites() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let past = record_readings_on(&store, &charted.chart_id, "past", "2026-10-01").await;

    let reply = send(
        &app,
        get(&past_exam_path(&charted.chart_id, &past), Some(&cookie)),
    )
    .await;

    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["id"], past);
    assert_eq!(body["exam_on"], "2026-10-01");
    assert_eq!(body["sites"].as_array().unwrap().len(), 3);
    assert_eq!(body["sites"][0]["tooth"], 5);
    assert_eq!(body["sites"][0]["site"], "L");
    assert_eq!(body["sites"][0]["depth_mm"], 2);
}

#[tokio::test]
async fn past_exam_route_does_not_serve_an_exam_through_another_chart_or_an_unknown_id() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let past = record_readings_on(&store, &charted.chart_id, "past", "2026-10-01").await;

    let other_chart = send(
        &app,
        get(&past_exam_path(UNKNOWN_CHART, &past), Some(&cookie)),
    )
    .await;
    let unknown = send(
        &app,
        get(
            &past_exam_path(&charted.chart_id, "01JA00000000000000000000FF"),
            Some(&cookie),
        ),
    )
    .await;

    assert_eq!(other_chart.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn perio_exam_reads_without_chart_view_are_forbidden_and_audited() {
    let (app, store, charted) = office().await;
    let past = record_readings_on(&store, &charted.chart_id, "past", "2026-10-01").await;
    let cookie = cookie(&app, FRONT_DESK).await;

    let list = send(
        &app,
        get(
            &exams_path(&charted.chart_id, &charted.building_day),
            Some(&cookie),
        ),
    )
    .await;
    let exam = send(
        &app,
        get(&past_exam_path(&charted.chart_id, &past), Some(&cookie)),
    )
    .await;

    assert_eq!(list.status, StatusCode::FORBIDDEN);
    assert_eq!(exam.status, StatusCode::FORBIDDEN);
    assert_eq!(
        audits(&store, FRONT_DESK, "list_perio_exams").await.len(),
        1
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "replay_perio_exam").await.len(),
        1
    );
}

#[tokio::test]
async fn posting_a_perio_print_answers_204_and_audits_it_and_front_desk_gets_403_and_a_denied_row()
{
    let (app, store, charted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let front_desk = cookie(&app, FRONT_DESK).await;

    let first = send(
        &app,
        post_empty(&perio_print_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(first.status, StatusCode::NO_CONTENT);
    assert!(first.body.is_empty());

    let second = send(
        &app,
        post_empty(&perio_print_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(second.status, StatusCode::NO_CONTENT);
    assert!(second.body.is_empty());

    let printed = (
        "success".to_string(),
        None,
        "chart".to_string(),
        charted.chart_id.clone(),
        Some(charted.patient_id.clone()),
    );
    assert_eq!(
        audits(&store, CLINICIAN, "print_perio_report").await,
        vec![printed.clone(), printed]
    );

    for bad_chart in [UNKNOWN_CHART, "not-a-chart"] {
        let missing = send(
            &app,
            post_empty(&perio_print_path(bad_chart), Some(&clinician)),
        )
        .await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        assert_eq!(missing.json()["error"], "not_found");
    }
    assert_eq!(
        audits(&store, CLINICIAN, "print_perio_report").await.len(),
        2
    );

    let denied = send(
        &app,
        post_empty(&perio_print_path(&charted.chart_id), Some(&front_desk)),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json()["error"], "forbidden");

    let denied_unknown = send(
        &app,
        post_empty(&perio_print_path(UNKNOWN_CHART), Some(&front_desk)),
    )
    .await;
    let denied_malformed = send(
        &app,
        post_empty(&perio_print_path("not-a-chart"), Some(&front_desk)),
    )
    .await;
    assert_eq!(denied_unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_unknown.body, denied.body);
    assert_eq!(denied_malformed.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_malformed.body, denied.body);

    assert_eq!(
        audits(&store, FRONT_DESK, "print_perio_report").await,
        vec![
            (
                "denied".to_string(),
                Some("chart.view".to_string()),
                "chart".to_string(),
                charted.chart_id.clone(),
                Some(charted.patient_id.clone()),
            ),
            (
                "denied".to_string(),
                Some("chart.view".to_string()),
                "chart".to_string(),
                UNKNOWN_CHART.to_string(),
                None,
            ),
            (
                "denied".to_string(),
                Some("chart.view".to_string()),
                "chart".to_string(),
                "not-a-chart".to_string(),
                None,
            ),
        ]
    );
}

#[tokio::test]
async fn a_user_without_chart_view_is_forbidden_and_the_denial_is_audited() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, FRONT_DESK).await;
    let state = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie))).await;
    let perio = send(&app, get(&perio_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(state.status, StatusCode::FORBIDDEN);
    assert_eq!(state.json()["error"], "forbidden");
    assert_eq!(perio.status, StatusCode::FORBIDDEN);
    assert_eq!(perio.json()["error"], "forbidden");
    let denied = (
        "denied".to_string(),
        Some("chart.view".to_string()),
        "chart".to_string(),
        charted.chart_id.clone(),
        Some(charted.patient_id.clone()),
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "chart_state").await,
        vec![denied.clone()]
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "current_perio_exam").await,
        vec![denied]
    );
}

#[tokio::test]
async fn an_open_break_glass_window_lets_a_user_without_chart_view_read() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, FRONT_DESK).await;
    let blocked = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie))).await;
    let entries_blocked = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    let stops_blocked = send(&app, get(&stops_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(entries_blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(stops_blocked.status, StatusCode::FORBIDDEN);
    store
        .call({
            let patient_id = charted.patient_id.clone();
            move |db| {
                breakglass::open_breakglass(
                    db,
                    &command(FRONT_DESK, "glass"),
                    &NewBreakglassUse {
                        patient_id: &patient_id,
                        reason_code: "patient_on_phone",
                        note: NOTE,
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap();
    let state = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie))).await;
    let perio = send(&app, get(&perio_path(&charted.chart_id), Some(&cookie))).await;
    let entries = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    let stops = send(&app, get(&stops_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(state.status, StatusCode::OK);
    assert_eq!(perio.status, StatusCode::OK);
    assert_eq!(entries.status, StatusCode::OK);
    assert_eq!(stops.status, StatusCode::OK);
    assert_eq!(
        state.json(),
        direct_state(
            &store,
            FRONT_DESK,
            &charted.chart_id,
            &charted.building_day,
            None
        )
        .await
    );
    let exam = store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                let reader = Reader {
                    user_id: FRONT_DESK,
                };
                let exam = perio::current_perio_exam(db, &reader, &chart_id)
                    .unwrap()
                    .unwrap();
                serde_json::to_value(perio_exam_payload(exam)).unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(perio.json(), exam);
    assert_eq!(
        entries.json(),
        direct_entries(&store, FRONT_DESK, &charted.chart_id).await
    );
    assert_eq!(
        stops.json(),
        direct_stops(&store, FRONT_DESK, &charted.chart_id).await
    );
}

#[tokio::test]
async fn chart_state_with_a_malformed_as_of_is_a_bad_request() {
    let (app, _store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let reply = send(
        &app,
        get(
            &state_path(&charted.chart_id, "as_of=11/03/2026"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "invalid_date");
}

#[tokio::test]
async fn a_selected_plan_is_drawn_only_when_its_version_and_view_are_both_given() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let plain = send(&app, get(&state_path(&charted.chart_id, ""), Some(&cookie)))
        .await
        .json();
    assert!(!plain.to_string().contains(&charted.plan_item_id));
    let selected = send(
        &app,
        get(
            &state_path(
                &charted.chart_id,
                &format!(
                    "plan_version_id={}&plan_view=current",
                    charted.plan_version_id
                ),
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(selected.status, StatusCode::OK);
    let body = selected.json();
    assert_eq!(
        body,
        direct_state(
            &store,
            CLINICIAN,
            &charted.chart_id,
            &charted.building_day,
            Some((&charted.plan_version_id, PlanView::Current)),
        )
        .await
    );
    assert!(body.to_string().contains(&charted.plan_item_id));
    let core_shows_it = store
        .call({
            let chart_id = charted.chart_id.clone();
            let building_day = charted.building_day.clone();
            let version_id = charted.plan_version_id.clone();
            let plan_item_id = charted.plan_item_id.clone();
            move |db| {
                let state = chart_state::chart_state(
                    db,
                    &Reader { user_id: CLINICIAN },
                    &chart_id,
                    parse_date(&building_day).unwrap(),
                    Some(SelectedPlan {
                        version_id: &version_id,
                        view: PlanView::Current,
                    }),
                )
                .unwrap();
                shows_plan_item(&state, &plan_item_id)
            }
        })
        .await
        .unwrap();
    assert!(core_shows_it);
    for query in [
        format!("plan_version_id={}", charted.plan_version_id),
        "plan_view=current".to_string(),
        format!(
            "plan_version_id={}&plan_view=sideways",
            charted.plan_version_id
        ),
    ] {
        let reply = send(
            &app,
            get(&state_path(&charted.chart_id, &query), Some(&cookie)),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(reply.json()["error"], "invalid_plan");
    }
}

fn plan_item_layer(body: &Value, plan_item_id: &str) -> Value {
    body["teeth"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|tooth| tooth["layers"].as_array().unwrap().iter())
        .find(|layer| layer["source"]["id"] == plan_item_id)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn the_chart_payload_marks_a_referred_plan_item_layer_referred() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let path = state_path(
        &charted.chart_id,
        &format!(
            "plan_version_id={}&plan_view=current",
            charted.plan_version_id
        ),
    );
    let before = send(&app, get(&path, Some(&cookie))).await.json();
    assert_eq!(
        plan_item_layer(&before, &charted.plan_item_id)["referred"],
        false
    );
    store
        .call({
            let plan_item_id = charted.plan_item_id.clone();
            move |db| {
                plans::set_plan_item_referred(
                    db,
                    &command(CLINICIAN, "refer-item"),
                    &plan_item_id,
                    true,
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
    let after = send(&app, get(&path, Some(&cookie))).await.json();
    assert_eq!(
        plan_item_layer(&after, &charted.plan_item_id)["referred"],
        true
    );
}

#[tokio::test]
async fn entries_and_stops_routes_return_the_core_reads() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, CLINICIAN).await;
    let entries = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    let stops = send(&app, get(&stops_path(&charted.chart_id), Some(&cookie))).await;
    let entries_again = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    let stops_again = send(&app, get(&stops_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(entries.status, StatusCode::OK);
    assert_eq!(stops.status, StatusCode::OK);
    assert_eq!(entries.json(), entries_again.json());
    assert_eq!(stops.json(), stops_again.json());
    assert_eq!(
        stops.json(),
        json!([
            { "date": BEFORE, "pinned": false },
            { "date": charted.building_day, "pinned": true },
            { "date": charted.utc_day, "pinned": false },
        ])
    );
    let body = entries.json();
    let ids: Vec<&str> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&charted.before_id.as_str()));
    assert!(ids.contains(&charted.building_day_id.as_str()));
    assert!(ids.contains(&charted.after_id.as_str()));
    assert!(!ids.contains(&charted.plan_item_id.as_str()));
    assert!(body.as_array().unwrap().iter().all(|entry| {
        entry["undoable_by_reader"].as_bool() == Some(true)
            && entry["undo_command_id"].as_str().is_some()
            && entry["stream"] == "procedure"
            && entry["allowed_actions"] == json!(["revised", "entered_in_error"])
            && entry["enter_in_error_refusal"].is_null()
    }));
    let opened = (
        "success".to_string(),
        None,
        "chart".to_string(),
        charted.chart_id.clone(),
        Some(charted.patient_id.clone()),
    );
    assert_eq!(
        audits(&store, CLINICIAN, "chart_entries").await,
        vec![opened.clone(), opened.clone()]
    );
    assert_eq!(
        audits(&store, CLINICIAN, "chart_stops").await,
        vec![opened.clone(), opened]
    );
    let missing_entries = send(&app, get(&entries_path(UNKNOWN_CHART), Some(&cookie))).await;
    let missing_stops = send(&app, get(&stops_path(UNKNOWN_CHART), Some(&cookie))).await;
    assert_eq!(missing_entries.status, StatusCode::NOT_FOUND);
    assert_eq!(missing_entries.json()["error"], "not_found");
    assert_eq!(missing_stops.status, StatusCode::NOT_FOUND);
    assert_eq!(missing_stops.json()["error"], "not_found");
    assert_eq!(audits(&store, CLINICIAN, "chart_entries").await.len(), 2);
    assert_eq!(audits(&store, CLINICIAN, "chart_stops").await.len(), 2);
    assert_eq!(
        entries.json(),
        direct_entries(&store, CLINICIAN, &charted.chart_id).await
    );
    assert_eq!(
        stops.json(),
        direct_stops(&store, CLINICIAN, &charted.chart_id).await
    );
}

#[tokio::test]
async fn entries_and_stops_without_chart_view_are_forbidden_and_the_denial_is_audited() {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, FRONT_DESK).await;
    let entries = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    let stops = send(&app, get(&stops_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(entries.status, StatusCode::FORBIDDEN);
    assert_eq!(entries.json()["error"], "forbidden");
    assert_eq!(stops.status, StatusCode::FORBIDDEN);
    assert_eq!(stops.json()["error"], "forbidden");
    let denied = (
        "denied".to_string(),
        Some("chart.view".to_string()),
        "chart".to_string(),
        charted.chart_id.clone(),
        Some(charted.patient_id.clone()),
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "chart_entries").await,
        vec![denied.clone()]
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "chart_stops").await,
        vec![denied]
    );
}

#[tokio::test]
async fn a_chart_entry_reports_its_own_provider_and_creating_event_position() {
    let (app, store, charted) = office().await;
    let finding_id = store
        .call({
            let chart_id = charted.chart_id.clone();
            move |db| {
                clinical::record_finding(
                    db,
                    &command(CLINICIAN, "history-caries"),
                    &RecordedFinding {
                        chart_id: &chart_id,
                        finding_type: "caries",
                        observed_on: parse_date(BEFORE).unwrap(),
                        target: Some(tooth("4", Some("O"))),
                        material: None,
                        alloy: None,
                        label: None,
                        missing_reason: None,
                        missing_tooth_override: None,
                    },
                )
                .map(|recorded| recorded.finding_id)
            }
        })
        .await
        .unwrap()
        .unwrap();
    let cookie = cookie(&app, CLINICIAN).await;
    let body = send(&app, get(&entries_path(&charted.chart_id), Some(&cookie))).await;
    assert_eq!(body.status, StatusCode::OK);
    let entries = body.json();
    let rows = entries.as_array().unwrap();
    let finding = rows.iter().find(|entry| entry["id"] == finding_id).unwrap();
    let procedure = rows
        .iter()
        .find(|entry| entry["id"] == charted.before_id)
        .unwrap();
    let (finding_position, procedure_position) = store
        .call({
            let finding_id = finding_id.clone();
            let procedure_id = charted.before_id.clone();
            move |db| {
                let position = |stream: &str, id: String| -> i64 {
                    db.conn()
                        .query_row(
                            "SELECT position FROM chart_event \
                             WHERE stream_type = ?1 AND stream_id = ?2 AND stream_seq = 1",
                            (stream, id),
                            |row| row.get(0),
                        )
                        .unwrap()
                };
                (
                    position("finding", finding_id),
                    position("procedure", procedure_id),
                )
            }
        })
        .await
        .unwrap();
    assert!(finding["provider"].is_null());
    assert_eq!(finding["position"], finding_position);
    assert_eq!(procedure["provider"], "Dr. Grace");
    assert_eq!(procedure["status"], "completed");
    assert_eq!(procedure["position"], procedure_position);
}

fn revise(db: &Db, code_id: &str, edition: i64, description: &str, retired: i64) {
    execute!(
        db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description, is_retired) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        (
            code_id,
            edition,
            format!("{edition:04}-01-01"),
            description,
            retired,
        ),
    );
}

#[tokio::test]
async fn procedure_code_catalog_uses_the_edition_in_force_on_the_home_office_day() {
    let (app, store, charted) = office().await;
    store
        .call(|db| {
            revise(db, RESTORATION, 2025, "Resin in force", 1);
            revise(db, RESTORATION, 2027, "Resin later", 0);
        })
        .await
        .unwrap();
    let clinician = cookie(&app, CLINICIAN).await;
    let codes = send(
        &app,
        get(&procedure_codes_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(codes.status, StatusCode::OK);
    assert_eq!(codes.json()["code_edition"], "2025");
    assert_eq!(
        codes.json()["codes"][0]["first_effective_from"],
        "2025-01-01"
    );
    assert_eq!(
        codes.json()["codes"][1]["first_effective_from"],
        Value::Null
    );
    assert_eq!(codes.json()["codes"][0]["code"], "T3001");
    assert_eq!(codes.json()["codes"][0]["label"], "Resin in force");
    assert_eq!(codes.json()["codes"][1]["label"], "T3002");
}

#[tokio::test]
async fn procedure_code_catalog_is_empty_when_no_edition_is_in_force() {
    let (app, store, charted) = office().await;
    store
        .call(|db| {
            revise(db, RESTORATION, 2027, "Resin later", 0);
        })
        .await
        .unwrap();
    let clinician = cookie(&app, CLINICIAN).await;
    let codes = send(
        &app,
        get(&procedure_codes_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(codes.status, StatusCode::OK);
    assert_eq!(codes.json()["code_edition"], "");
    assert_eq!(
        codes.json()["codes"][0]["first_effective_from"],
        "2027-01-01"
    );
    assert_eq!(codes.json()["codes"][0]["label"], "T3001");
}

#[tokio::test]
async fn procedure_code_catalog_and_the_open_crown_match_the_chart() {
    let (app, store, charted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let codes = send(
        &app,
        get(&procedure_codes_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    let planned = send(
        &app,
        get(&planned_items_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(codes.status, StatusCode::OK);
    assert_eq!(planned.status, StatusCode::OK);
    assert_eq!(
        codes.json(),
        direct_procedure_codes(&store, CLINICIAN, &charted.chart_id).await
    );
    assert_eq!(
        planned.json(),
        direct_planned_items(&store, CLINICIAN, &charted.chart_id).await
    );
    assert_eq!(codes.json()["code_edition"], "");
    assert_eq!(codes.json()["codes"][0]["code"], "T3001");
    assert_eq!(codes.json()["codes"][0]["chart_effect"], "restoration");
    assert_eq!(codes.json()["codes"][0]["label"], "T3001");
    assert_eq!(codes.json()["codes"][1]["code"], "T3002");
    assert_eq!(codes.json()["codes"][1]["chart_effect"], "crown");
    let item = &planned.json()[0];
    assert_eq!(item["plan_item_id"], charted.plan_item_id);
    assert_eq!(item["procedure_code_id"], CROWN);
    assert_eq!(item["label"], "crown");
    assert_eq!(item["phase"], 1);
    assert!(item["material"].is_null());
    assert!(item["alloy"].is_null());
    assert_eq!(item["target"]["tooth"], "30");
    assert_eq!(item["target"]["numbering_system"], "universal");
    let missing_codes = send(
        &app,
        get(&procedure_codes_path(UNKNOWN_CHART), Some(&clinician)),
    )
    .await;
    let missing_items = send(
        &app,
        get(&planned_items_path(UNKNOWN_CHART), Some(&clinician)),
    )
    .await;
    assert_eq!(missing_codes.status, StatusCode::NOT_FOUND);
    assert_eq!(missing_items.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn planned_items_route_returns_entry_order_within_a_phase() {
    const THIRD: &str = "01JA0000000000000000000309";
    let mut db = Db::create_prakari_in_memory(chart_clock()).unwrap();
    db.set_id_source(IdSource::descending());
    let store = Store::spawn(db);
    let charted = store.call(charted).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let chart_id = charted.chart_id.clone();
    let version_id = charted.plan_version_id.clone();
    store
        .call({
            let version_id = version_id.clone();
            move |db| {
                execute!(
                    db,
                    "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
                     VALUES (?1, ?2, 'T3009', 'restoration')",
                    (THIRD, PRACTICE),
                );
                let plan_id: String = db
                    .conn()
                    .query_row(
                        "SELECT plan_id FROM treatment_plan_version WHERE id = ?1",
                        [&version_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                plans::save_plan_version(
                    db,
                    &command(CLINICIAN, "ordered-plan"),
                    &PlanVersion {
                        plan: PlanTarget::ExistingPlan { plan_id: &plan_id },
                        label: "Ordered",
                        items: &[
                            PlannedItem {
                                procedure_code_id: CROWN,
                                phase: 2,
                                target: Some(tooth("3", None)),
                                material: None,
                                alloy: None,
                            },
                            PlannedItem {
                                procedure_code_id: RESTORATION,
                                phase: 1,
                                target: Some(tooth("14", Some("O"))),
                                material: None,
                                alloy: None,
                            },
                            PlannedItem {
                                procedure_code_id: THIRD,
                                phase: 2,
                                target: Some(tooth("30", None)),
                                material: None,
                                alloy: None,
                            },
                        ],
                    },
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
    let clinician = cookie(&app, CLINICIAN).await;
    let planned = send(&app, get(&planned_items_path(&chart_id), Some(&clinician))).await;
    assert_eq!(planned.status, StatusCode::OK);
    let items = planned.json();
    let codes: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["procedure_code_id"].as_str().unwrap())
        .collect();
    assert_eq!(codes, [RESTORATION, CROWN, THIRD]);
    assert!(
        items[1]["plan_item_id"].as_str().unwrap() > items[2]["plan_item_id"].as_str().unwrap()
    );
}

#[tokio::test]
async fn open_planned_items_hide_a_completed_item_until_its_procedure_is_entered_in_error() {
    let (app, store, charted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let chart_id = charted.chart_id.clone();
    let plan_item_id = charted.plan_item_id.clone();
    let on = charted.building_day.clone();
    let procedure_id = store
        .call({
            let chart_id = chart_id.clone();
            let plan_item_id = plan_item_id.clone();
            move |db| {
                seed_edition(db, CROWN);
                clinical::complete_procedure(
                    db,
                    &command(CLINICIAN, "complete-crown"),
                    &CompletedProcedure {
                        chart_id: &chart_id,
                        procedure_code_id: CROWN,
                        service_date: parse_date(&on).unwrap(),
                        provider_id: PROVIDER,
                        office_id: OFFICE,
                        target: tooth("30", None),
                        plan_item_id: Some(&plan_item_id),
                        material: None,
                        alloy: None,
                        missing_tooth_override: None,
                        appointment_id: None,
                    },
                )
                .unwrap()
                .procedure_id
            }
        })
        .await
        .unwrap();
    let hidden = send(&app, get(&planned_items_path(&chart_id), Some(&clinician))).await;
    assert_eq!(hidden.status, StatusCode::OK);
    assert!(
        hidden
            .json()
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["plan_item_id"] != plan_item_id)
    );
    store
        .call(move |db| {
            clinical_corrections::enter_in_error(
                db,
                &command(CLINICIAN, "crown-entered-in-error"),
                ClinicalStream::Procedure(&procedure_id),
                "entered in error",
            )
            .unwrap()
        })
        .await
        .unwrap();
    let listed = send(&app, get(&planned_items_path(&chart_id), Some(&clinician))).await;
    assert_eq!(listed.status, StatusCode::OK);
    let items = listed.json();
    let item = items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["plan_item_id"] == plan_item_id)
        .unwrap();
    assert_eq!(item["procedure_code_id"], CROWN);
    assert_eq!(item["target"]["tooth"], "30");
}

#[tokio::test]
async fn procedure_codes_and_planned_items_without_chart_view_are_forbidden_and_the_denial_is_audited()
 {
    let (app, store, charted) = office().await;
    let cookie = cookie(&app, FRONT_DESK).await;
    let codes = send(
        &app,
        get(&procedure_codes_path(&charted.chart_id), Some(&cookie)),
    )
    .await;
    let planned = send(
        &app,
        get(&planned_items_path(&charted.chart_id), Some(&cookie)),
    )
    .await;
    assert_eq!(codes.status, StatusCode::FORBIDDEN);
    assert_eq!(codes.json()["error"], "forbidden");
    assert_eq!(planned.status, StatusCode::FORBIDDEN);
    assert_eq!(planned.json()["error"], "forbidden");
    let denied = (
        "denied".to_string(),
        Some("chart.view".to_string()),
        "chart".to_string(),
        charted.chart_id.clone(),
        Some(charted.patient_id.clone()),
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "chart_procedure_codes").await,
        vec![denied.clone()]
    );
    assert_eq!(
        audits(&store, FRONT_DESK, "open_planned_items").await,
        vec![denied]
    );
}

#[tokio::test]
async fn plan_version_route_returns_the_latest_version_null_without_a_plan_and_denies_without_chart_view()
 {
    let (app, store, charted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let reply = send(
        &app,
        get(&plan_version_path(&charted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({ "version_id": charted.plan_version_id })
    );
    let bare_id = store.call(unplanned_chart).await.unwrap();
    let bare = send(&app, get(&plan_version_path(&bare_id), Some(&clinician))).await;
    assert_eq!(bare.status, StatusCode::OK);
    assert_eq!(bare.json(), json!({ "version_id": null }));
    let desk = cookie(&app, FRONT_DESK).await;
    let denied = send(
        &app,
        get(&plan_version_path(&charted.chart_id), Some(&desk)),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json()["error"], "forbidden");
    assert_eq!(
        audits(&store, FRONT_DESK, "latest_plan_version_id").await,
        vec![(
            "denied".to_string(),
            Some("chart.view".to_string()),
            "chart".to_string(),
            charted.chart_id,
            Some(charted.patient_id),
        )]
    );
}

#[tokio::test]
async fn chart_reads_without_a_session_are_unauthorized() {
    let (app, _store, charted) = office().await;
    let state = send(&app, get(&state_path(&charted.chart_id, ""), None)).await;
    let perio = send(&app, get(&perio_path(&charted.chart_id), None)).await;
    let entries = send(&app, get(&entries_path(&charted.chart_id), None)).await;
    let codes = send(&app, get(&procedure_codes_path(&charted.chart_id), None)).await;
    let planned = send(&app, get(&planned_items_path(&charted.chart_id), None)).await;
    let stops = send(&app, get(&stops_path(&charted.chart_id), None)).await;
    assert_eq!(state.status, StatusCode::UNAUTHORIZED);
    assert_eq!(state.json()["error"], "unauthenticated");
    assert_eq!(perio.status, StatusCode::UNAUTHORIZED);
    assert_eq!(perio.json()["error"], "unauthenticated");
    assert_eq!(entries.status, StatusCode::UNAUTHORIZED);
    assert_eq!(entries.json()["error"], "unauthenticated");
    assert_eq!(codes.status, StatusCode::UNAUTHORIZED);
    assert_eq!(codes.json()["error"], "unauthenticated");
    assert_eq!(planned.status, StatusCode::UNAUTHORIZED);
    assert_eq!(planned.json()["error"], "unauthenticated");
    assert_eq!(stops.status, StatusCode::UNAUTHORIZED);
    assert_eq!(stops.json()["error"], "unauthenticated");
}

#[test]
fn building_day_projection_keeps_a_procedure_completed_on_that_day() {
    let db = Db::create_prakari_in_memory(chart_clock()).unwrap();
    let charted = charted(&db);
    let state = chart_state::chart_state(
        &db,
        &Reader { user_id: CLINICIAN },
        &charted.chart_id,
        parse_date(&charted.building_day).unwrap(),
        None,
    )
    .unwrap();
    assert!(shows_procedure(&state, &charted.building_day_id));
    assert!(shows_procedure(&state, &charted.before_id));
    assert!(!shows_procedure(&state, &charted.after_id));
}

fn entry_ref(stream: ChartEntryStream, status: &str) -> ChartEntryRef {
    entry_ref_of(stream, status, "restoration")
}

fn entry_ref_of(stream: ChartEntryStream, status: &str, kind: &str) -> ChartEntryRef {
    ChartEntryRef {
        id: "01JA0000000000000000000099".to_string(),
        stream,
        command_id: "01JA0000000000000000000098".to_string(),
        tooth: Some("14".to_string()),
        surfaces: None,
        region_kind: None,
        region: None,
        kind: kind.to_string(),
        material: None,
        label: String::new(),
        status: status.to_string(),
        date: parse_date(BEFORE).unwrap(),
        provider: None,
        position: 0,
        undoable_by_reader: false,
        undo_command_id: None,
        is_extraction: kind == "extraction",
    }
}

#[test]
fn chart_entry_allowed_actions_come_from_the_lifecycle() {
    let recorded = ChartEntryPayload::from(entry_ref(ChartEntryStream::Finding, "recorded"));
    assert_eq!(
        recorded.allowed_actions,
        vec![
            ChartEntryActionPayload::Revised,
            ChartEntryActionPayload::Resolved,
            ChartEntryActionPayload::EnteredInError,
        ]
    );
    assert_eq!(recorded.enter_in_error_refusal, None);

    let resolved = ChartEntryPayload::from(entry_ref(ChartEntryStream::Finding, "resolved"));
    assert_eq!(
        resolved.allowed_actions,
        vec![
            ChartEntryActionPayload::Revised,
            ChartEntryActionPayload::EnteredInError,
        ]
    );
    assert_eq!(resolved.enter_in_error_refusal, None);

    let finding_error =
        ChartEntryPayload::from(entry_ref(ChartEntryStream::Finding, "entered_in_error"));
    assert!(finding_error.allowed_actions.is_empty());
    assert_eq!(
        finding_error.enter_in_error_refusal.as_deref(),
        Some("entered in error")
    );

    let completed = ChartEntryPayload::from(entry_ref(ChartEntryStream::Procedure, "completed"));
    assert_eq!(
        completed.allowed_actions,
        vec![
            ChartEntryActionPayload::Revised,
            ChartEntryActionPayload::EnteredInError,
        ]
    );
    assert_eq!(completed.enter_in_error_refusal, None);

    let extraction = ChartEntryPayload::from(entry_ref_of(
        ChartEntryStream::Procedure,
        "completed",
        "extraction",
    ));
    assert_eq!(
        extraction.allowed_actions,
        vec![
            ChartEntryActionPayload::Revised,
            ChartEntryActionPayload::CauseRevised,
            ChartEntryActionPayload::EnteredInError,
        ]
    );
    let mistaken_extraction = ChartEntryPayload::from(entry_ref_of(
        ChartEntryStream::Procedure,
        "entered_in_error",
        "extraction",
    ));
    assert!(mistaken_extraction.allowed_actions.is_empty());

    let procedure_error =
        ChartEntryPayload::from(entry_ref(ChartEntryStream::Procedure, "entered_in_error"));
    assert!(procedure_error.allowed_actions.is_empty());
    assert_eq!(
        procedure_error.enter_in_error_refusal.as_deref(),
        Some("entered in error")
    );

    let no_procedure = ChartEntryPayload::from(entry_ref(ChartEntryStream::Procedure, "nope"));
    assert_eq!(
        no_procedure.allowed_actions,
        vec![ChartEntryActionPayload::Completed]
    );
    assert_eq!(
        no_procedure.enter_in_error_refusal.as_deref(),
        Some("no procedure")
    );

    let no_finding = ChartEntryPayload::from(entry_ref(ChartEntryStream::Finding, "nope"));
    assert_eq!(
        no_finding.allowed_actions,
        vec![ChartEntryActionPayload::Recorded]
    );
    assert_eq!(
        no_finding.enter_in_error_refusal.as_deref(),
        Some("no finding")
    );
}

async fn expected_lab_cases(
    store: &Store,
    lab_case_id: &str,
    charted: &Charted,
    visit_date: Value,
    visit_date_withheld: bool,
    fee_cents: Value,
) -> Value {
    let (lab_id, provider_name, seat_visit): (String, String, Option<(String, String, String)>) =
        store
            .call(|db| {
                db.conn()
                    .query_row(
                        "SELECT lab.id, provider.name, appointment.id, appointment.office_id, \
                                appointment.starts_local \
                         FROM lab_case \
                         JOIN lab ON lab.id = lab_case.lab_id \
                         JOIN provider ON provider.id = lab_case.provider_id \
                         LEFT JOIN appointment ON appointment.id = lab_case.appointment_id",
                        [],
                        |row| {
                            let appt: Option<String> = row.get(2)?;
                            let visit = match appt {
                                Some(id) => Some((id, row.get(3)?, row.get(4)?)),
                                None => None,
                            };
                            Ok((row.get(0)?, row.get(1)?, visit))
                        },
                    )
                    .unwrap()
            })
            .await
            .unwrap();
    let seat_visits = match (visit_date_withheld, seat_visit) {
        (false, Some((appointment_id, office_id, starts_local))) => json!([{
            "appointment_id": appointment_id,
            "office_id": office_id,
            "date": &starts_local[..10],
            "starts_local": starts_local
        }]),
        _ => json!([]),
    };
    json!([{
        "id": lab_case_id,
        "items": [{ "plan_item_id": charted.plan_item_id, "item_text": "#30 T3002 T3002" }],
        "lab_id": lab_id,
        "lab_name": "Dental Arts",
        "provider_name": provider_name,
        "material": "Zirconia",
        "shade": null,
        "impression_on": "2020-01-01",
        "impression_method": "impression",
        "stage": "sent",
        "due_on": "2026-11-18",
        "sent_on": charted.building_day,
        "at_lab_on": null,
        "shipped_on": null,
        "received_on": null,
        "cost_cents": null,
        "invoice_number": null,
        "invoiced_on": null,
        "fee_cents": fee_cents,
        "margin_cents": null,
        "visit_date": visit_date,
        "visit_date_withheld": visit_date_withheld,
        "seat_visits": seat_visits,
        "overdue": false,
        "allowed_actions": ["acknowledge", "ship", "receive", "invoice", "link_visit"]
    }])
}

#[tokio::test]
async fn post_predetermination_with_structured_items_records_per_item_amounts_reduction_and_refuses_invalid_payloads()
 {
    let (app, store, charted) = office().await;
    store
        .call({
            let charted = charted.clone();
            move |db| {
                insure_populated(
                    db,
                    &charted,
                    [
                        ("primary", "'amount', 0, 'unlimited', NULL"),
                        ("secondary", "'unlimited', NULL, 'unlimited', NULL"),
                    ],
                );
                execute!(
                    db,
                    "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Standard')",
                    (PHASE_SCHEDULE, PRACTICE),
                );
                execute!(
                    db,
                    "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
                    (PHASE_SCHEDULE, PRACTICE),
                );
                insert_phase_fee(db, CROWN, 148_500);
            }
        })
        .await
        .unwrap();
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let req_path = format!(
        "/api/patients/{}/predetermination-requests",
        charted.patient_id
    );
    let sent = send(
        &app,
        predetermination_request(
            &req_path,
            &front_desk,
            json!({
                "idempotency_key": "req-structured",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "document_ids": [],
                "narrative": "Full coverage crown needed.",
            }),
        ),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.json());
    let request_id = sent.json()["request_id"].as_str().unwrap().to_string();

    let path = format!("/api/patients/{}/predeterminations", charted.patient_id);
    let bad_approved_total = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "bad-approved-total",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "number": "PD-BAD-APP",
                "approved_cents": 90000,
                "expires_on": "2027-11-03",
                "request_id": request_id,
                "patient_portion_cents": 74250,
                "items": [{
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 74250,
                    "patient_portion_cents": 74250,
                    "coinsurance_pct": 50,
                    "reduction_reason": "50% coinsurance on pontic"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(bad_approved_total.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_approved_total.json()["error"],
        "predetermination_totals_mismatch"
    );

    let bad_patient_total = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "bad-patient-total",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "number": "PD-BAD-PAT",
                "approved_cents": 74250,
                "expires_on": "2027-11-03",
                "request_id": request_id,
                "patient_portion_cents": 58500,
                "items": [{
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 74250,
                    "patient_portion_cents": 74250,
                    "coinsurance_pct": 50,
                    "reduction_reason": "50% coinsurance on pontic"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(bad_patient_total.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_patient_total.json()["error"],
        "predetermination_totals_mismatch"
    );

    for (key, items_json) in [
        (
            "dup-items",
            json!([
                {
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 37125,
                    "patient_portion_cents": 37125
                },
                {
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 37125,
                    "patient_portion_cents": 37125
                }
            ]),
        ),
        (
            "unknown-item",
            json!([{
                "plan_item_id": "01JA00000000000000000000FF",
                "approved_cents": 74250,
                "patient_portion_cents": 74250
            }]),
        ),
    ] {
        let bad_items = send(
            &app,
            predetermination_request(
                &path,
                &front_desk,
                json!({
                    "idempotency_key": key,
                    "coverage_id": "01JA0000000000000000000230",
                    "plan_item_ids": [charted.plan_item_id],
                    "number": "PD-BAD-ITEMS",
                    "approved_cents": 74250,
                    "expires_on": "2027-11-03",
                    "items": items_json
                }),
            ),
        )
        .await;
        assert_eq!(bad_items.status, StatusCode::CONFLICT, "{key}");
        assert_eq!(
            bad_items.json()["error"],
            "predetermination_items_mismatch",
            "{key}"
        );
    }

    let bad_coinsurance = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "bad-co",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "number": "PD-BAD-CO",
                "approved_cents": 74250,
                "expires_on": "2027-11-03",
                "items": [{
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 74250,
                    "patient_portion_cents": 74250,
                    "coinsurance_pct": 105
                }]
            }),
        ),
    )
    .await;
    assert_eq!(bad_coinsurance.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_coinsurance.json()["error"],
        "predetermination_coinsurance_invalid"
    );

    let recorded = send(
        &app,
        predetermination_request(
            &path,
            &front_desk,
            json!({
                "idempotency_key": "ok-structured",
                "coverage_id": "01JA0000000000000000000230",
                "plan_item_ids": [charted.plan_item_id],
                "number": "PD-STRUCT-2026",
                "approved_cents": 74250,
                "expires_on": "2027-11-03",
                "request_id": request_id,
                "patient_portion_cents": 74250,
                "items": [{
                    "plan_item_id": charted.plan_item_id,
                    "approved_cents": 74250,
                    "patient_portion_cents": 74250,
                    "coinsurance_pct": 50,
                    "reduction_reason": "50% coinsurance on pontic"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());
    let id = recorded.json()["predetermination_id"]
        .as_str()
        .unwrap()
        .to_string();

    let summary = send(
        &app,
        get(&summary_path(&charted.chart_id), Some(&clinician)),
    )
    .await
    .json();
    assert_eq!(summary["predetermination_requests"], json!([]));
    assert_eq!(
        summary["predeterminations"],
        json!([{
            "id": id,
            "number": "PD-STRUCT-2026",
            "plan_name": "Plan primary",
            "approved_cents": 74250,
            "patient_portion_cents": 74250,
            "expires_on": "2027-11-03",
            "expired": false,
            "plan_item_ids": [charted.plan_item_id],
            "items": [{
                "plan_item_id": charted.plan_item_id,
                "approved_cents": 74250,
                "patient_portion_cents": 74250,
                "coinsurance_pct": 50,
                "reduction_reason": "50% coinsurance on pontic",
                "reduced": true
            }]
        }])
    );
}
