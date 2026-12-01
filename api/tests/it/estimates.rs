use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::clinical::AnatomicalTargetInput;
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const CLINICIAN: &str = "01JA0000000000000000000010";
const FRONT_DESK: &str = "01JA0000000000000000000011";
const CROWN_CODE: &str = "01JA0000000000000000000C10";
const BUILDUP_CODE: &str = "01JA0000000000000000000C11";
const PRACTICE_SCHEDULE: &str = "01JA0000000000000000000C20";
const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000C21";
const CARRIER: &str = "01JA0000000000000000000C30";
const PLAN: &str = "01JA0000000000000000000C31";
const COVERAGE: &str = "01JA0000000000000000000C32";
const UNKNOWN_CHART: &str = "01JA00000000000000000000FE";
const CROWN_FEE: i64 = 145_000;
const CROWN_ALLOWED: i64 = 118_000;
const BUILDUP_FEE: i64 = 35_000;
const BUILDUP_ALLOWED: i64 = 28_500;
const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2026. The payer's EOB decides.";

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

struct Quoted {
    chart_id: String,
    patient_id: String,
    crown_id: String,
    buildup_id: String,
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

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap()
}

fn clock() -> Clock {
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

fn code(db: &Db, id: &str, cdt: &str, label: &str) {
    execute!(
        db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
        (id, PRACTICE, cdt),
    );
    execute!(
        db,
        "INSERT INTO procedurecode_revision \
         (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', ?2)",
        (id, label),
    );
}

fn fee(db: &Db, schedule: &str, code_id: &str, cents: i64) {
    execute!(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, '2020-01-01', ?3)",
        (schedule, code_id, cents),
    );
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn quote_chart(db: &Db) -> Quoted {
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
    code(db, CROWN_CODE, "D2740", "Porcelain crown");
    code(db, BUILDUP_CODE, "D2950", "Core buildup");
    execute!(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Practice')",
        (PRACTICE_SCHEDULE, PRACTICE),
    );
    execute!(
        db,
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        (PRACTICE_SCHEDULE, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'PPO allowed')",
        (ALLOWED_SCHEDULE, PRACTICE),
    );
    fee(db, PRACTICE_SCHEDULE, CROWN_CODE, CROWN_FEE);
    fee(db, PRACTICE_SCHEDULE, BUILDUP_CODE, BUILDUP_FEE);
    fee(db, ALLOWED_SCHEDULE, CROWN_CODE, CROWN_ALLOWED);
    fee(db, ALLOWED_SCHEDULE, BUILDUP_CODE, BUILDUP_ALLOWED);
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
    plans::save_plan_version(
        db,
        &command(CLINICIAN, "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chart_id,
            },
            label: "Crown and buildup",
            items: &[
                PlannedItem {
                    procedure_code_id: BUILDUP_CODE,
                    phase: 2,
                    target: None,
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: CROWN_CODE,
                    phase: 1,
                    target: Some(tooth("14")),
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap();
    execute!(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental')",
        (CARRIER, PRACTICE),
    );
    execute!(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Delta PPO', ?4, 'amount', 0, 'percent', 50, 'unlimited', NULL)",
        (PLAN, PRACTICE, CARRIER, ALLOWED_SCHEDULE),
    );
    execute!(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          ordinal, effective_from, member_id) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01', 'DELTA-14')",
        (COVERAGE, &chart_id, PLAN, &person_id),
    );
    let item = |code: &str| -> String {
        db.conn()
            .query_row(
                "SELECT item.id FROM treatment_plan_item item \
                 JOIN procedurecode ON procedurecode.id = item.procedure_code_id \
                 WHERE procedurecode.code = ?1",
                [code],
                |row| row.get(0),
            )
            .unwrap()
    };
    Quoted {
        chart_id,
        patient_id,
        crown_id: item("D2740"),
        buildup_id: item("D2950"),
    }
}

async fn office() -> (Router, Store, Quoted) {
    let store = Store::spawn(Db::create_prakari_in_memory(clock()).unwrap());
    let quoted = store.call(quote_chart).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store, quoted)
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

fn estimate_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/estimate")
}

fn summary_path(chart_id: &str) -> String {
    format!("/api/charts/{chart_id}/summary")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EstimateAudit {
    outcome: String,
    permission: Option<String>,
    patient_id: Option<String>,
    target_id: Option<String>,
    user_id: String,
}

fn estimate_audits(db: &Db) -> Vec<EstimateAudit> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT outcome, permission, patient_id, target_id, user_id \
             FROM audit_event WHERE action = 'patient_estimate' AND command_id IS NULL \
             ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(EstimateAudit {
                outcome: row.get(0)?,
                permission: row.get(1)?,
                patient_id: row.get(2)?,
                target_id: row.get(3)?,
                user_id: row.get(4)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn the_estimate_route_returns_lines_totals_and_coverages_in_cents_for_the_w10_01_figures() {
    let (app, _store, quoted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let reply = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({
            "chart_id": quoted.chart_id,
            "patient_id": quoted.patient_id,
            "calculated_at": "2026-11-04T02:00:00.000Z",
            "coverages": [{
                "coverage_id": COVERAGE,
                "ordinal": "primary",
                "carrier_name": "Delta Dental",
                "plan_name": "Delta PPO",
                "plan_kind": "ppo",
                "monthly_capitation_cents": null,
                "member_id": "DELTA-14",
                "in_network": true,
                "verified_on": null,
                "verification_outcome": null,
                "annual_max_source": null,
                "annual_max_source_detail": null,
                "annual_max_used_cents": null,
                "annual_max_remaining_cents": null,
                "family_annual_max_cents": null,
                "family_annual_max_used_cents": null,
                "family_annual_max_remaining_cents": null
            }],
            "lines": [
                {
                    "plan_item_id": quoted.crown_id,
                    "code": "D2740",
                    "label": "Porcelain crown",
                    "target": "14",
                    "phase": 1,
                    "fee_cents": CROWN_FEE,
                    "allowed_cents": CROWN_ALLOWED,
                    "writeoff_cents": 27_000,
                    "insurer_cents": 59_000,
                    "patient_cents": 59_000,
                    "basis": { "kind": "estimate", "note": ESTIMATE_NOTE }
                },
                {
                    "plan_item_id": quoted.buildup_id,
                    "code": "D2950",
                    "label": "Core buildup",
                    "target": null,
                    "phase": 2,
                    "fee_cents": BUILDUP_FEE,
                    "allowed_cents": BUILDUP_ALLOWED,
                    "writeoff_cents": 6_500,
                    "insurer_cents": 14_250,
                    "patient_cents": 14_250,
                    "basis": { "kind": "estimate", "note": ESTIMATE_NOTE }
                }
            ],
            "totals": {
                "fee_cents": 180_000,
                "writeoff_cents": 33_500,
                "insurer_cents": 73_250,
                "patient_cents": 73_250
            }
        })
    );
}

#[tokio::test]
async fn the_estimate_route_is_forbidden_without_chart_view_and_answers_an_unknown_chart_like_the_summary_route()
 {
    let (app, store, quoted) = office().await;
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let denied = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&front_desk)),
    )
    .await;
    let denied_summary = send(
        &app,
        get(&summary_path(&quoted.chart_id), Some(&front_desk)),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json(), denied_summary.json());
    let denied_rows = store.call(estimate_audits).await.unwrap();
    assert_eq!(
        denied_rows,
        vec![EstimateAudit {
            outcome: "denied".to_string(),
            permission: Some("chart.view".to_string()),
            patient_id: Some(quoted.patient_id.clone()),
            target_id: Some(quoted.chart_id.clone()),
            user_id: FRONT_DESK.to_string(),
        }]
    );
    let unknown = send(&app, get(&estimate_path(UNKNOWN_CHART), Some(&clinician))).await;
    let unknown_summary = send(&app, get(&summary_path(UNKNOWN_CHART), Some(&clinician))).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.json(), unknown_summary.json());
    assert_eq!(
        store
            .call(|db| {
                db.conn()
                    .query_row(
                        "SELECT COUNT(*) FROM audit_event \
                         WHERE action = 'patient_estimate' AND outcome = 'success'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap(),
        0
    );
    let opened = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(opened.status, StatusCode::OK);
    let rows = store.call(estimate_audits).await.unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.outcome == "success")
            .cloned()
            .collect::<Vec<_>>(),
        vec![EstimateAudit {
            outcome: "success".to_string(),
            permission: None,
            patient_id: Some(quoted.patient_id.clone()),
            target_id: Some(quoted.chart_id.clone()),
            user_id: CLINICIAN.to_string(),
        }]
    );
}

#[tokio::test]
async fn the_estimate_route_reports_the_latest_verification_date_and_outcome_on_coverage() {
    let (app, _store, quoted) = office().await;
    let clinician = cookie(&app, CLINICIAN).await;
    let post = |body: Value| {
        Request::builder()
            .method(Method::POST)
            .uri(format!(
                "/api/patients/{}/coverage/{COVERAGE}/verifications",
                quoted.patient_id
            ))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, &clinician)
            .body(Body::from(body.to_string()))
            .unwrap()
    };

    let first = send(
        &app,
        post(json!({
            "idempotency_key": "ver-1",
            "outcome": "benefits_not_confirmed",
            "verified_on": "2026-10-30",
            "source": "phone",
            "reference": "CALL-1"
        })),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);

    let unconfirmed = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(unconfirmed.status, StatusCode::OK);
    assert_eq!(
        unconfirmed.json()["coverages"],
        json!([{
            "coverage_id": COVERAGE,
            "ordinal": "primary",
            "carrier_name": "Delta Dental",
            "plan_name": "Delta PPO",
            "plan_kind": "ppo",
            "monthly_capitation_cents": null,
            "member_id": "DELTA-14",
            "in_network": true,
            "verified_on": "2026-10-30",
            "verification_outcome": "benefits_not_confirmed",
            "annual_max_source": null,
            "annual_max_source_detail": null,
            "annual_max_used_cents": null,
            "annual_max_remaining_cents": null,
            "family_annual_max_cents": null,
            "family_annual_max_used_cents": null,
            "family_annual_max_remaining_cents": null
        }])
    );

    let second = send(
        &app,
        post(json!({
            "idempotency_key": "ver-2",
            "outcome": "benefits_confirmed",
            "verified_on": "2026-11-02",
            "source": "portal",
            "reference": "PORTAL-22"
        })),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);

    let confirmed = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(confirmed.status, StatusCode::OK);
    assert_eq!(
        confirmed.json()["coverages"],
        json!([{
            "coverage_id": COVERAGE,
            "ordinal": "primary",
            "carrier_name": "Delta Dental",
            "plan_name": "Delta PPO",
            "plan_kind": "ppo",
            "monthly_capitation_cents": null,
            "member_id": "DELTA-14",
            "in_network": true,
            "verified_on": "2026-11-02",
            "verification_outcome": "benefits_confirmed",
            "annual_max_source": null,
            "annual_max_source_detail": null,
            "annual_max_used_cents": null,
            "annual_max_remaining_cents": null,
            "family_annual_max_cents": null,
            "family_annual_max_used_cents": null,
            "family_annual_max_remaining_cents": null
        }])
    );
}

fn post_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn accumulator_corrections_route_enforces_201_refusals_permissions_idempotency_and_updates_estimate_source()
 {
    let (app, store, quoted) = office().await;
    let hyg_id = "01JA0000000000000000000C49";
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Hygienist')",
                    [hyg_id],
                )
                .unwrap();
            assign(db, hyg_id, "hyg");
        })
        .await
        .unwrap();
    let front_desk = cookie(&app, FRONT_DESK).await;
    let clinician = cookie(&app, CLINICIAN).await;
    let hygienist = cookie(&app, hyg_id).await;
    let path = format!(
        "/api/patients/{}/coverages/{}/accumulator-corrections",
        quoted.patient_id, COVERAGE
    );

    let denied = send(
        &app,
        post_json(
            &path,
            Some(&hygienist),
            json!({
                "idempotency_key": "hyg-denied",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let unknown_patient = send(
        &app,
        post_json(
            &format!(
                "/api/patients/01JA0000000000000000009999/coverages/{COVERAGE}/accumulator-corrections"
            ),
            Some(&front_desk),
            json!({
                "idempotency_key": "unk-pat",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(unknown_patient.status, StatusCode::NOT_FOUND);

    let unknown_cov = send(
        &app,
        post_json(
            &format!(
                "/api/patients/{}/coverages/01JA0000000000000000009999/accumulator-corrections",
                quoted.patient_id
            ),
            Some(&front_desk),
            json!({
                "idempotency_key": "unk-cov",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(unknown_cov.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_cov.json()["error"], "unknown_coverage");

    let unknown_field = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "bad-field",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "EOB #1",
                "extra": true
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let unlimited_refusal = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "unlimited-plan",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(unlimited_refusal.status, StatusCode::CONFLICT);
    assert_eq!(unlimited_refusal.json()["error"], "plan_has_no_annual_max");

    store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE insurance_plan SET annual_max_kind = 'amount', annual_max_cents = 150000 \
                     WHERE id = ?1",
                    [PLAN],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let blank_source = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "blank-src",
                "scope": "patient",
                "used_cents": 10_000,
                "source": "   "
            }),
        ),
    )
    .await;
    assert_eq!(blank_source.status, StatusCode::CONFLICT);
    assert_eq!(blank_source.json()["error"], "accumulator_source_required");

    let negative_used = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "neg-used",
                "scope": "patient",
                "used_cents": -1,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(negative_used.status, StatusCode::CONFLICT);
    assert_eq!(negative_used.json()["error"], "accumulator_used_negative");

    let no_family_max = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "no-fam",
                "scope": "family",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(no_family_max.status, StatusCode::CONFLICT);
    assert_eq!(no_family_max.json()["error"], "plan_has_no_family_max");

    let bad_year_start = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "bad-ys",
                "scope": "patient",
                "benefit_year_start": "2026-03-15",
                "used_cents": 10_000,
                "source": "EOB #1"
            }),
        ),
    )
    .await;
    assert_eq!(bad_year_start.status, StatusCode::CONFLICT);
    assert_eq!(bad_year_start.json()["error"], "invalid_benefit_year_start");

    let practice_est = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(practice_est.status, StatusCode::OK);
    assert_eq!(
        practice_est.json()["coverages"][0]["annual_max_source"],
        "practice"
    );
    assert_eq!(
        practice_est.json()["coverages"][0]["annual_max_remaining_cents"],
        150_000
    );

    let corr_body = json!({
        "idempotency_key": "corr-1465",
        "scope": "patient",
        "used_cents": 146_500,
        "source": "EOB #4412",
        "note": "paper EOB"
    });
    let created = send(&app, post_json(&path, Some(&front_desk), corr_body.clone())).await;
    assert_eq!(created.status, StatusCode::CREATED);
    let created_json = created.json();
    let adjustment_id = created_json["adjustment_id"].as_str().unwrap().to_string();
    assert_eq!(
        created_json,
        json!({
            "adjustment_id": adjustment_id,
            "used_cents": 146_500,
            "remaining_cents": 3_500,
            "source": "EOB #4412"
        })
    );

    let replayed = send(&app, post_json(&path, Some(&front_desk), corr_body)).await;
    assert_eq!(replayed.status, StatusCode::CREATED);
    assert_eq!(replayed.json(), created_json);

    let conflict = send(
        &app,
        post_json(
            &path,
            Some(&front_desk),
            json!({
                "idempotency_key": "corr-1465",
                "scope": "patient",
                "used_cents": 140_000,
                "source": "EOB #4412"
            }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.json()["error"], "idempotency_key_reused");

    let eob_est = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(eob_est.status, StatusCode::OK);
    let cov = &eob_est.json()["coverages"][0];
    assert_eq!(cov["annual_max_source"], "eob_correction");
    assert_eq!(cov["annual_max_source_detail"], "EOB #4412");
    assert_eq!(cov["annual_max_used_cents"], 146_500);
    assert_eq!(cov["annual_max_remaining_cents"], 3_500);
    assert_eq!(eob_est.json()["totals"]["insurer_cents"], 3_500);

    let verify = send(
        &app,
        post_json(
            &format!(
                "/api/patients/{}/coverage/{COVERAGE}/verifications",
                quoted.patient_id
            ),
            Some(&front_desk),
            json!({
                "idempotency_key": "ver-payer",
                "outcome": "benefits_confirmed",
                "verified_on": "2026-11-03",
                "source": "portal",
                "annual_max_remaining_cents": 50_000
            }),
        ),
    )
    .await;
    assert_eq!(verify.status, StatusCode::OK);

    let payer_est = send(
        &app,
        get(&estimate_path(&quoted.chart_id), Some(&clinician)),
    )
    .await;
    assert_eq!(payer_est.status, StatusCode::OK);
    let payer_cov = &payer_est.json()["coverages"][0];
    assert_eq!(payer_cov["annual_max_source"], "payer");
    assert_eq!(payer_cov["annual_max_source_detail"], Value::Null);
    assert_eq!(payer_cov["annual_max_used_cents"], 100_000);
    assert_eq!(payer_cov["annual_max_remaining_cents"], 50_000);
}
