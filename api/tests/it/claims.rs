use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::claims::{self, EobLine};
use prakari::commands::CommandRequest;
use prakari::demo::{DEMO_BILLING_USER_ID, DEMO_OFFICE_ID, DEMO_PRACTICE_ID};
use prakari::local_time;
use prakari::messaging::{
    Acknowledgement, ClearinghouseTransport, OutboundMessage, TransportError, run_outbox_once,
};
use serde_json::{Value, json};
use tower::ServiceExt;

const BARE_USER: &str = "01JD0000000000000000009992";
const PREPARE_ONLY: &str = "01JD0000000000000000009993";
const ADJUDICATE_ONLY: &str = "01JD0000000000000000009994";
const POST_PAYMENT_ONLY: &str = "01JD0000000000000000009995";
const VIEW_ONLY: &str = "01JD0000000000000000009996";
const OTHER_BUILDING: &str = "01JD0000000000000000000080";
const OTHER_OFFICE: &str = "01JD0000000000000000000081";
const OTHER_PREPARER: &str = "01JD0000000000000000000082";
const HOME_PREPARER: &str = "01JD0000000000000000000083";
const MISSING: &str = "01JD00000000000000000099ZZ";
const MALFORMED: &str = "not-an-id";
const CLAIMS_CHART_NUMBER: &str = "C-1023";
const OTHER_CHART_NUMBER: &str = "C-1001";
const UNCOVERED_CHART_NUMBER: &str = "C-1019";
const FEE_CENTS: i64 = 180_000;
const ALLOWED_CENTS: i64 = 146_500;
const WRITE_OFF_CENTS: i64 = 33_500;
const PAID_CENTS: i64 = 73_250;
const PATIENT_CENTS: i64 = 73_250;

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn error(&self) -> String {
        self.json()["error"].as_str().unwrap().to_string()
    }

    fn message(&self) -> String {
        self.json()["message"].as_str().unwrap().to_string()
    }
}

struct Desk {
    app: Router,
    store: Store,
    cookie: String,
}

async fn send(app: &Router, request: Request<Body>) -> (Reply, Option<String>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    });
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (Reply { status, body }, set_cookie)
}

fn request(method: Method, path: &str, cookie: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let (reply, cookie) = send(
        app,
        request(
            Method::POST,
            "/api/session",
            None,
            Some(json!({ "user_id": user_id })),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    cookie.unwrap()
}

const LIMITED_USERS: [(&str, &[&str]); 4] = [
    (PREPARE_ONLY, &["claim.prepare"]),
    (ADJUDICATE_ONLY, &["claim.adjudicate"]),
    (POST_PAYMENT_ONLY, &["claim.post_payment"]),
    (VIEW_ONLY, &["claim.view"]),
];

async fn desk() -> Desk {
    desk_on(startup::every_day_demo_store().unwrap()).await
}

static NEXT_CLAIM_SHARE: AtomicUsize = AtomicUsize::new(0);

struct SharedFiles {
    root: PathBuf,
}

impl SharedFiles {
    fn new() -> SharedFiles {
        let root = std::env::temp_dir().join(format!(
            "prakari-api-claim-documents-{}-{}",
            std::process::id(),
            NEXT_CLAIM_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        SharedFiles { root }
    }

    fn put(&self, chart_id: &str, file_name: &str) -> String {
        let relative = format!("{chart_id}/{file_name}");
        let path = self.root.join(&relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, file_name.as_bytes()).unwrap();
        relative
    }
}

impl Drop for SharedFiles {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

async fn sharing_desk() -> (Desk, SharedFiles) {
    let files = SharedFiles::new();
    let store =
        startup::demo_store_sharing(Some(&files.root), &prakari::demo::EVERY_WEEKDAY).unwrap();
    (desk_on(store).await, files)
}

async fn desk_on(store: Store) -> Desk {
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Bare')",
                    [BARE_USER],
                )
                .unwrap();
            for (user, permissions) in LIMITED_USERS {
                db.conn()
                    .execute("INSERT INTO user (id, name) VALUES (?1, 'Limited')", [user])
                    .unwrap();
                db.conn()
                    .execute("INSERT INTO role (id, name) VALUES (?1, 'Limited')", [user])
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                         VALUES (?1, ?1, ?1, '2000-01-01')",
                        [user],
                    )
                    .unwrap();
                for permission in permissions {
                    db.conn()
                        .execute(
                            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                            [user, permission],
                        )
                        .unwrap();
                }
            }
        })
        .await
        .unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, DEMO_BILLING_USER_ID).await;
    Desk { app, store, cookie }
}

impl Desk {
    async fn as_user(&self, user_id: &str) -> Desk {
        Desk {
            app: self.app.clone(),
            store: self.store.clone(),
            cookie: sign_in(&self.app, user_id).await,
        }
    }

    async fn get(&self, path: &str) -> Reply {
        send(
            &self.app,
            request(Method::GET, path, Some(&self.cookie), None),
        )
        .await
        .0
    }

    async fn post(&self, path: &str, body: Value) -> Reply {
        send(
            &self.app,
            request(Method::POST, path, Some(&self.cookie), Some(body)),
        )
        .await
        .0
    }

    async fn patient(&self, chart_number: &'static str) -> String {
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT target_id FROM external_identifier WHERE raw_value = ?1",
                        [chart_number],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str) -> i64 {
        self.store
            .call(move |db| db.conn().query_row(sql, [], |row| row.get(0)).unwrap())
            .await
            .unwrap()
    }

    async fn execute(&self, sql: String) {
        self.store
            .call(move |db| {
                db.conn().execute(&sql, []).unwrap();
            })
            .await
            .unwrap();
    }

    async fn claims(&self, patient_id: &str) -> Value {
        let reply = self
            .get(&format!("/api/patients/{patient_id}/claims"))
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }

    async fn ledger(&self, patient_id: &str) -> Value {
        let reply = self
            .get(&format!("/api/patients/{patient_id}/ledger"))
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }

    async fn chart_money(&self, patient_id: &str) -> Value {
        let patient_id = patient_id.to_string();
        let chart_id: String = self
            .store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [patient_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap();
        self.as_user(CLINICIAN)
            .await
            .get(&format!("/api/charts/{chart_id}/summary"))
            .await
            .json()["money"]
            .clone()
    }

    async fn create(&self, patient_id: &str, key: &str) -> Reply {
        let view = self.claims(patient_id).await;
        self.post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": key,
                "coverage_id": view["coverages"][0]["coverage_id"],
                "procedure_ids": unclaimed_ids(&view),
            }),
        )
        .await
    }

    async fn created_claim(&self, patient_id: &str, key: &str) -> String {
        let reply = self.create(patient_id, key).await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()["claim_id"].as_str().unwrap().to_string()
    }

    async fn submit(&self, claim_id: &str, key: &str) -> Reply {
        self.post(
            &format!("/api/claims/{claim_id}/submit"),
            json!({ "idempotency_key": key }),
        )
        .await
    }

    async fn submitted_claim(&self, patient_id: &str) -> String {
        let claim_id = self.created_claim(patient_id, "create").await;
        let reply = self.submit(&claim_id, "submit").await;
        assert_eq!(reply.status, StatusCode::OK);
        claim_id
    }

    async fn eob(&self, claim_id: &str, body: Value) -> Reply {
        self.post(&format!("/api/claims/{claim_id}/eob"), body)
            .await
    }

    async fn close(&self, claim_id: &str, key: &str) -> Reply {
        self.post(
            &format!("/api/claims/{claim_id}/close"),
            json!({ "idempotency_key": key }),
        )
        .await
    }

    async fn discard(&self, claim_id: &str, key: &str) -> Reply {
        self.post(
            &format!("/api/claims/{claim_id}/discard"),
            json!({ "idempotency_key": key }),
        )
        .await
    }

    async fn replace(&self, claim_id: &str, body: Value) -> Reply {
        self.post(&format!("/api/claims/{claim_id}/replace"), body)
            .await
    }

    async fn event_types(&self, claim_id: &str) -> Vec<String> {
        let claim_id = claim_id.to_string();
        self.store
            .call(move |db| {
                let mut statement = db
                    .conn()
                    .prepare(
                        "SELECT type FROM chart_event \
                         WHERE stream_type = 'claim' AND stream_id = ?1 \
                         ORDER BY stream_seq",
                    )
                    .unwrap();
                statement
                    .query_map([&claim_id], |row| row.get(0))
                    .unwrap()
                    .map(|row| row.unwrap())
                    .collect()
            })
            .await
            .unwrap()
    }

    async fn event_recorded_at(&self, claim_id: &str, event_type: &str) -> String {
        let claim_id = claim_id.to_string();
        let event_type = event_type.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT recorded_at FROM chart_event \
                         WHERE stream_type = 'claim' AND stream_id = ?1 AND type = ?2",
                        [claim_id, event_type],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn claim_card(&self, patient_id: &str) -> Value {
        self.claims(patient_id).await["claims"][0].clone()
    }
}

fn unclaimed_ids(view: &Value) -> Vec<Value> {
    view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .map(|procedure| procedure["procedure_id"].clone())
        .collect()
}

fn eob_line(line: &Value) -> Value {
    let (write_off, paid, patient) = match line["code"].as_str().unwrap() {
        "DEMO-CRN" => (27_000, 59_000, 59_000),
        "DEMO-BLD" => (6_500, 14_250, 14_250),
        other => panic!("unexpected code {other}"),
    };
    json!({
        "procedure_id": line["procedure_id"],
        "allowed_cents": line["allowed_cents"],
        "write_off_cents": write_off,
        "paid_cents": paid,
        "patient_cents": patient,
        "reason_codes": ["CO-45"],
    })
}

fn eob_body(card: &Value, key: &str) -> Value {
    let lines: Vec<Value> = card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(eob_line)
        .collect();
    json!({
        "idempotency_key": key,
        "office_id": DEMO_OFFICE_ID,
        "method": "check",
        "lines": lines,
    })
}

async fn money_rows(desk: &Desk) -> Vec<i64> {
    let mut rows = Vec::new();
    for sql in [
        "SELECT COUNT(*) FROM receipt",
        "SELECT COUNT(*) FROM journal_entry",
        "SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'",
        "SELECT COUNT(*) FROM command",
    ] {
        rows.push(desk.count(sql).await);
    }
    rows
}

#[tokio::test]
async fn the_claims_of_the_demo_claims_patient_list_the_delta_coverage_and_the_unclaimed_procedures()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let view = desk.claims(&patient_id).await;
    assert_eq!(view["claims"], json!([]));
    let coverage = &view["coverages"][0];
    assert_eq!(coverage["carrier"], "Delta");
    assert_eq!(coverage["plan"], "PPO");
    assert_eq!(coverage["ordinal"], "primary");
    assert_eq!(coverage["member_id"], "DL-1048213");
    assert_eq!(coverage["group_number"], "GRP-4471");
    assert_eq!(coverage["effective_to"], Value::Null);
    let days = view["unclaimed"].as_array().unwrap();
    assert_eq!(days.len(), 1);
    let procedures: Vec<(&str, &str, Option<&str>, i64)> = days[0]["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|procedure| {
            (
                procedure["code"].as_str().unwrap(),
                procedure["tooth"].as_str().unwrap(),
                procedure["surfaces"].as_str(),
                procedure["fee_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        procedures,
        [
            ("DEMO-CRN", "14", None, 145_000),
            ("DEMO-BLD", "14", Some("MO"), 35_000),
        ]
    );
    assert_eq!(days[0]["procedures"][0]["provider"], "Dr. Naomi Abernathy");
}

#[tokio::test]
async fn a_created_claim_shows_the_frozen_identifiers_the_allowed_total_and_submit_and_discard() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    desk.created_claim(&patient_id, "create").await;
    let view = desk.claims(&patient_id).await;
    assert_eq!(view["unclaimed"], json!([]));
    let card = &view["claims"][0];
    assert_eq!(card["status"], "created");
    assert_eq!(card["carrier"], "Delta");
    assert_eq!(card["plan"], "PPO");
    assert_eq!(card["fee_cents"], FEE_CENTS);
    assert_eq!(card["allowed_cents"], ALLOWED_CENTS);
    assert_eq!(
        card["billing"],
        json!({ "billing_npi": "0987654321", "tax_id": "84-1234567", "place_of_service": "11" })
    );
    assert_eq!(card["identifiers"]["member_id"], "DL-1048213");
    assert_eq!(card["identifiers"]["group_number"], "GRP-4471");
    assert_eq!(card["identifiers"]["relationship"], "self");
    assert_eq!(
        card["allowed_actions"],
        json!(["submit", "attach", "discard"])
    );
    let lines = card["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    let crown = lines
        .iter()
        .find(|line| line["code"] == "DEMO-CRN")
        .unwrap();
    assert_eq!(crown["tooth"], "14");
    assert_eq!(crown["surfaces"], Value::Null);
    assert_eq!(crown["npi"], "1234567890");
    assert_eq!(crown["fee_cents"], 145_000);
    assert_eq!(crown["allowed_cents"], 118_000);
    assert_eq!(crown["eob"], Value::Null);
    let buildup = lines
        .iter()
        .find(|line| line["code"] == "DEMO-BLD")
        .unwrap();
    assert_eq!(buildup["surfaces"], "MO");
    assert_eq!(buildup["allowed_cents"], 28_500);
}

#[tokio::test]
async fn submitting_moves_the_amount_to_awaiting_insurance_and_offers_the_eob_and_close() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    let submitted = desk.submit(&claim_id, "submit").await;
    assert_eq!(submitted.status, StatusCode::OK);
    assert!(submitted.json()["event_id"].is_string());
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(card["status"], "submitted");
    assert!(card["submitted_at"].is_string());
    assert_eq!(
        card["allowed_actions"],
        json!(["reject", "deny", "post_eob", "close"])
    );
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["insurance_pending_cents"], FEE_CENTS);
    assert_eq!(ledger["patient_due_cents"], 0);
    let again = desk.submit(&claim_id, "submit-again").await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "claim_already_submitted");
    assert_eq!(again.message(), "This claim has already been submitted.");
}

#[tokio::test]
async fn the_ledger_carries_the_insurers_estimate_and_its_basis_apart_from_what_the_patient_owes_and_keeps_the_patients_part_after_submit()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let unknown = desk.ledger(&patient_id).await;
    assert_eq!(unknown["patient_due_cents"], FEE_CENTS);
    assert_eq!(unknown["insurance_estimate_cents"], 0);
    assert_eq!(unknown["write_off_estimate_cents"], 0);
    assert_eq!(
        unknown["insurance_estimate_basis"],
        json!({"kind": "unknown", "note": "The plan's deductible, coinsurance or annual max is not on file."})
    );
    plan_with_a_known_fifty_percent_coinsurance(&desk).await;
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], FEE_CENTS);
    assert_eq!(ledger["patient_due_cents"], 73_250);
    assert_eq!(ledger["insurance_estimate_cents"], 73_250);
    assert_eq!(ledger["write_off_estimate_cents"], 33_500);
    assert_eq!(
        ledger["insurance_estimate_basis"],
        json!({
            "kind": "estimate",
            "note": "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides."
        })
    );
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["write_off_pending_cents"], 0);
    assert_eq!(
        desk.chart_money(&patient_id).await,
        json!({
            "balance_cents": FEE_CENTS,
            "patient_due_cents": 73_250,
            "insurance_estimate_cents": 73_250,
            "write_off_estimate_cents": 33_500,
            "insurance_pending_cents": 0,
            "write_off_pending_cents": 0
        })
    );
    desk.submitted_claim(&patient_id).await;
    assert_eq!(
        desk.chart_money(&patient_id).await,
        json!({
            "balance_cents": FEE_CENTS,
            "patient_due_cents": 73_250,
            "insurance_estimate_cents": 0,
            "write_off_estimate_cents": 33_500,
            "insurance_pending_cents": 73_250,
            "write_off_pending_cents": 0
        })
    );
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["balance_cents"], FEE_CENTS);
    assert_eq!(after["patient_due_cents"], 73_250);
    assert_eq!(after["insurance_estimate_cents"], 0);
    assert_eq!(after["write_off_estimate_cents"], 33_500);
    assert_eq!(after["insurance_pending_cents"], 73_250);
    assert_eq!(after["write_off_pending_cents"], 0);
    assert_eq!(
        after["insurance_estimate_basis"],
        ledger["insurance_estimate_basis"]
    );
}

#[tokio::test]
async fn a_keyed_eob_posts_the_write_off_and_payment_closes_the_claim_and_leaves_patient_owes() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let posted = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(posted.status, StatusCode::OK);
    let body = posted.json();
    assert!(body["receipt_id"].is_string());
    assert_eq!(body["write_off_cents"], WRITE_OFF_CENTS);
    assert_eq!(body["paid_cents"], PAID_CENTS);
    assert_eq!(body["patient_cents"], PATIENT_CENTS);
    assert_eq!(body["displaced_cents"], 0);
    let after = desk.claim_card(&patient_id).await;
    assert_eq!(after["status"], "closed");
    assert_eq!(after["allowed_actions"], json!(["unpost_payment"]));
    let crown = after["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["code"] == "DEMO-CRN")
        .unwrap();
    assert_eq!(
        crown["eob"],
        json!({
            "allowed": 118_000,
            "write_off": 27_000,
            "paid": 59_000,
            "patient": 59_000,
            "reason_codes": ["CO-45"],
        })
    );
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], PATIENT_CENTS);
    assert_eq!(ledger["patient_due_cents"], PATIENT_CENTS);
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["pending_claims"], json!([]));
    let kinds: Vec<&str> = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"write_off"));
    assert!(kinds.contains(&"insurance_payment"));
}

const CROWN_PAID_BY_PATIENT_CENTS: i64 = 70_000;
const DISPLACED_CENTS: i64 = 11_000;
const CLAIMS_ONLY_USER: &str = "01JD0000000000000000009997";

fn crown_of(card: &Value) -> String {
    card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["code"] == "DEMO-CRN")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn patient_pays_toward_the_crown(desk: &Desk, patient_id: &str, card: &Value) {
    let reply = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "patient-pays",
                "tender": "card",
                "amount_cents": CROWN_PAID_BY_PATIENT_CENTS,
                "allocations": [{
                    "procedure_id": crown_of(card),
                    "amount_cents": CROWN_PAID_BY_PATIENT_CENTS,
                }],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[tokio::test]
async fn an_eob_that_moves_the_patients_payment_to_credit_is_409_with_the_sentence_until_the_figure_is_confirmed()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    patient_pays_toward_the_crown(&desk, &patient_id, &card).await;
    let before = money_rows(&desk).await;
    let mut stale = eob_body(&card, "stale");
    stale["confirmed_displaced_cents"] = json!(DISPLACED_CENTS - 1);
    for body in [eob_body(&card, "unconfirmed"), stale] {
        let reply = desk.eob(&claim_id, body).await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(reply.error(), "eob_displaces_patient_payments");
        assert_eq!(reply.json()["displaced_cents"], DISPLACED_CENTS);
        assert_eq!(
            reply.message(),
            "Delta is paying $110.00 that the patient already paid on DEMO-CRN. Move $110.00 of the patient's payments to credit?"
        );
    }
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_eob' AND outcome = 'failed'"
        )
        .await,
        2
    );
}

#[tokio::test]
async fn an_eob_with_the_confirmed_figure_posts_reports_what_moved_to_credit_and_replays_on_its_key()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    patient_pays_toward_the_crown(&desk, &patient_id, &card).await;
    let mut body = eob_body(&card, "confirmed");
    body["confirmed_displaced_cents"] = json!(DISPLACED_CENTS);
    let posted = desk.eob(&claim_id, body.clone()).await;
    assert_eq!(posted.status, StatusCode::OK);
    assert_eq!(posted.json()["displaced_cents"], DISPLACED_CENTS);
    assert_eq!(posted.json()["paid_cents"], PAID_CENTS);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "closed");
    assert_eq!(
        desk.ledger(&patient_id).await["credit_cents"],
        DISPLACED_CENTS
    );
    let before = money_rows(&desk).await;
    let replay = desk.eob(&claim_id, body).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), posted.json());
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn an_eob_that_moves_the_patients_payment_without_money_receive_is_403_with_one_denied_row() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    patient_pays_toward_the_crown(&desk, &patient_id, &card).await;
    desk.store
        .call(|db| {
            for sql in [
                "INSERT INTO user (id, name) VALUES ('01JD0000000000000000009997', 'Claims only')",
                "INSERT INTO role (id, name) VALUES ('01JD0000000000000000009997', 'Claims only')",
                "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                 VALUES ('01JD0000000000000000009997', '01JD0000000000000000009997', \
                         '01JD0000000000000000009997', '2000-01-01')",
                "INSERT INTO role_permission (role_id, permission) \
                 VALUES ('01JD0000000000000000009997', 'claim.adjudicate'), \
                        ('01JD0000000000000000009997', 'claim.post_payment')",
            ] {
                db.conn().execute(sql, []).unwrap();
            }
        })
        .await
        .unwrap();
    let claims_only = desk.as_user(CLAIMS_ONLY_USER).await;
    let before = money_rows(&desk).await;
    let reply = claims_only
        .eob(&claim_id, eob_body(&card, "no-receive"))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_count(&desk, "post_eob", "money.receive").await, 1);
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn an_eob_replayed_with_the_same_key_writes_nothing_and_a_different_body_is_409() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let first = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(first.status, StatusCode::OK);
    let before = money_rows(&desk).await;
    let replay = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), first.json());
    assert_eq!(money_rows(&desk).await, before);
    let mut different = eob_body(&card, "eob");
    different["method"] = json!("eft");
    let reused = desk.eob(&claim_id, different).await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.error(), "idempotency_key_reused");
    assert_eq!(
        reused.message(),
        "That request was already sent with different details. Start it again."
    );
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn an_eob_that_does_not_balance_names_the_code_and_numbers_and_posts_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let mut body = eob_body(&card, "eob");
    for line in body["lines"].as_array_mut().unwrap() {
        if line["write_off_cents"] == 6_500 {
            line["patient_cents"] = json!(14_249);
        }
    }
    let before = money_rows(&desk).await;
    let reply = desk.eob(&claim_id, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "eob_does_not_balance");
    assert_eq!(
        reply.message(),
        "DEMO-BLD: write-off, paid and patient add up to $349.99 but the fee is $350.00"
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_eob' AND outcome = 'failed'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn an_eob_whose_allowed_is_below_paid_names_the_code_and_amounts_and_posts_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let mut body = eob_body(&card, "eob-below");
    for line in body["lines"].as_array_mut().unwrap() {
        if line["write_off_cents"] == 27_000 {
            line["allowed_cents"] = json!(40_404);
            line["write_off_cents"] = json!(2_222);
            line["paid_cents"] = json!(110_270);
            line["patient_cents"] = json!(32_508);
        }
    }
    let before = money_rows(&desk).await;
    let reply = desk.eob(&claim_id, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "eob_allowed_below_paid");
    assert_eq!(
        reply.message(),
        "Line DEMO-CRN: the allowed amount ($404.04) cannot be less than the amount paid ($1102.70)."
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_eob' AND outcome = 'failed'"
        )
        .await,
        1
    );

    let mut equal_body = eob_body(&card, "eob-equal");
    for line in equal_body["lines"].as_array_mut().unwrap() {
        if line["write_off_cents"] == 27_000 {
            line["allowed_cents"] = json!(110_270);
            line["write_off_cents"] = json!(27_000);
            line["paid_cents"] = json!(110_270);
            line["patient_cents"] = json!(7_730);
        }
    }
    let accepted = desk.eob(&claim_id, equal_body).await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "closed");
}

#[tokio::test]
async fn an_eob_before_the_charge_is_posted_says_which_charge_and_posts_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCOVERED_CHART_NUMBER).await;
    let plans = desk.get("/api/insurance-plans").await.json();
    let cigna = plans
        .as_array()
        .unwrap()
        .iter()
        .find(|plan| plan["carrier_name"] == "Cigna" && plan["name"] == "PPO")
        .unwrap();
    let lookup = patient_id.clone();
    let person_id: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE id = ?1",
                    [lookup],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let covered = desk
        .post(
            &format!("/api/patients/{patient_id}/coverage"),
            json!({
                "idempotency_key": "coverage",
                "insurance_plan_id": cigna["insurance_plan_id"],
                "subscriber_person_id": person_id,
                "subscriber_relationship": "self",
                "member_id": "CG-7731204",
                "ordinal": "primary",
                "effective_from": "2000-01-01",
            }),
        )
        .await;
    assert_eq!(covered.status, StatusCode::OK);
    let view = desk.claims(&patient_id).await;
    let procedure = &view["unclaimed"][0]["procedures"][0];
    let created = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": "create",
                "coverage_id": view["coverages"][0]["coverage_id"],
                "procedure_ids": [procedure["procedure_id"]],
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK);
    let claim_id = created.json()["claim_id"].as_str().unwrap().to_string();
    assert_eq!(
        desk.submit(&claim_id, "submit").await.status,
        StatusCode::OK
    );
    let fee = procedure["fee_cents"].clone();
    let before = money_rows(&desk).await;
    let reply = desk
        .eob(
            &claim_id,
            json!({
                "idempotency_key": "eob",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": [{
                    "procedure_id": procedure["procedure_id"],
                    "allowed_cents": fee,
                    "write_off_cents": 0,
                    "paid_cents": fee,
                    "patient_cents": 0,
                }],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "charge_not_posted");
    assert_eq!(
        reply.message(),
        format!(
            "Post the charge for {} before posting this EOB",
            procedure["code"].as_str().unwrap()
        )
    );
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn an_eob_in_a_closed_period_is_409_period_closed_and_posts_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    desk.execute("UPDATE practice SET closed_through = '2999-01-01'".to_string())
        .await;
    let before = money_rows(&desk).await;
    let reply = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "period_closed");
    assert_eq!(
        reply.message(),
        "The books are closed through Jan 1, so nothing can be posted on or before that day."
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn an_eob_names_each_lifecycle_and_amount_refusal() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    let card = desk.claim_card(&patient_id).await;
    let unsubmitted = desk.eob(&claim_id, eob_body(&card, "early")).await;
    assert_eq!(unsubmitted.status, StatusCode::CONFLICT);
    assert_eq!(unsubmitted.error(), "claim_not_submitted");
    assert_eq!(
        unsubmitted.message(),
        "Submit the claim before posting its EOB or closing it."
    );
    assert_eq!(
        desk.close(&claim_id, "early-close").await.error(),
        "claim_not_submitted"
    );
    desk.submit(&claim_id, "submit").await;
    let mut negative = eob_body(&card, "negative");
    negative["lines"][0]["write_off_cents"] = json!(-1);
    let negative_reply = desk.eob(&claim_id, negative).await;
    assert_eq!(negative_reply.error(), "eob_amount_negative");
    assert_eq!(negative_reply.message(), "EOB amounts cannot be negative.");
    let mut short = eob_body(&card, "short");
    short["lines"].as_array_mut().unwrap().pop();
    let short_reply = desk.eob(&claim_id, short).await;
    assert_eq!(short_reply.error(), "eob_lines_do_not_match_claim");
    assert_eq!(
        short_reply.message(),
        "The EOB needs exactly one line for each procedure on the claim."
    );
    let mut empty = eob_body(&card, "empty");
    empty["lines"] = json!([]);
    assert_eq!(
        desk.eob(&claim_id, empty).await.error(),
        "eob_lines_do_not_match_claim"
    );
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn an_eob_on_an_adjudicated_or_closed_claim_is_409() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let lines: Vec<(String, i64, i64, i64, i64)> = card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(eob_line)
        .map(|line| {
            (
                line["procedure_id"].as_str().unwrap().to_string(),
                line["allowed_cents"].as_i64().unwrap(),
                line["write_off_cents"].as_i64().unwrap(),
                line["paid_cents"].as_i64().unwrap(),
                line["patient_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    let adjudicated_id = claim_id.clone();
    desk.store
        .call(move |db| {
            let eob: Vec<EobLine> = lines
                .iter()
                .map(
                    |(procedure_id, allowed, write_off, paid, patient)| EobLine {
                        procedure_id,
                        allowed_cents: *allowed,
                        write_off_cents: *write_off,
                        insurer_cents: *paid,
                        patient_cents: *patient,
                        open_cents: 0,
                        reason_codes: &[],
                    },
                )
                .collect();
            claims::adjudicate_claim(
                db,
                &CommandRequest {
                    user_id: DEMO_BILLING_USER_ID,
                    idempotency_key: "adjudicate-only",
                    request_hash: "hash",
                },
                &adjudicated_id,
                &eob,
            )
            .unwrap();
        })
        .await
        .unwrap();
    let adjudicated = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(adjudicated.status, StatusCode::CONFLICT);
    assert_eq!(adjudicated.error(), "claim_already_adjudicated");
    assert_eq!(
        adjudicated.message(),
        "This claim already has its EOB posted."
    );
    assert_eq!(desk.close(&claim_id, "close").await.status, StatusCode::OK);
    let closed = desk.eob(&claim_id, eob_body(&card, "again")).await;
    assert_eq!(closed.status, StatusCode::CONFLICT);
    assert_eq!(closed.error(), "claim_already_closed");
    assert_eq!(closed.message(), "This claim is closed.");
    assert_eq!(
        desk.close(&claim_id, "close-again").await.error(),
        "claim_already_closed"
    );
}

#[tokio::test]
async fn discarding_a_draft_claim_frees_its_procedures_for_a_new_claim() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    let claimed = unclaimed_ids(&desk.claims(&patient_id).await);
    assert_eq!(claimed, Vec::<Value>::new());
    let discarded = desk.discard(&claim_id, "discard").await;
    assert_eq!(discarded.status, StatusCode::OK);
    assert!(discarded.json()["event_id"].is_string());
    let view = desk.claims(&patient_id).await;
    assert_eq!(view["claims"][0]["status"], "discarded");
    assert_eq!(view["claims"][0]["allowed_actions"], json!([]));
    assert!(!unclaimed_ids(&view).is_empty());
    let rebuilt = desk.created_claim(&patient_id, "rebuild").await;
    assert_ne!(rebuilt, claim_id);
}

#[tokio::test]
async fn a_draft_claim_offers_submit_then_discard() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    desk.created_claim(&patient_id, "create").await;
    assert_eq!(
        desk.claim_card(&patient_id).await["allowed_actions"],
        json!(["submit", "attach", "discard"])
    );
}

#[tokio::test]
async fn discarding_refuses_a_submitted_claim_and_a_discarded_one_with_staff_sentences() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let submitted = desk.submitted_claim(&patient_id).await;
    let refused = desk.discard(&submitted, "discard-submitted").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_already_submitted");
    assert_eq!(refused.message(), "This claim has already been submitted.");
    assert_eq!(desk.close(&submitted, "close").await.status, StatusCode::OK);
    let closed = desk.discard(&submitted, "discard-closed").await;
    assert_eq!(closed.error(), "claim_already_closed");
    let draft = desk.created_claim(&patient_id, "second").await;
    assert_eq!(desk.discard(&draft, "first").await.status, StatusCode::OK);
    let twice = desk.discard(&draft, "again").await;
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(twice.error(), "claim_already_discarded");
    assert_eq!(twice.message(), "This claim was discarded.");
}

#[tokio::test]
async fn discarding_needs_claim_prepare_and_nothing_else() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    let adjudicate_only = desk.as_user(ADJUDICATE_ONLY).await;
    assert_eq!(
        adjudicate_only.discard(&claim_id, "d").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        denied_count(&desk, "discard_claim", "claim.prepare").await,
        1
    );
    assert_eq!(desk.claim_card(&patient_id).await["status"], "created");
    let prepare_only = desk.as_user(PREPARE_ONLY).await;
    assert_eq!(
        prepare_only.discard(&claim_id, "d2").await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn closing_a_submitted_claim_without_an_eob_leaves_the_amount_with_the_patient() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let closed = desk.close(&claim_id, "close").await;
    assert_eq!(closed.status, StatusCode::OK);
    assert!(closed.json()["event_id"].is_string());
    assert_eq!(desk.claim_card(&patient_id).await["status"], "closed");
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["patient_due_cents"], FEE_CENTS);
    let replay = desk.close(&claim_id, "close").await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), closed.json());
}

#[tokio::test]
async fn creating_a_claim_replays_on_the_same_key_and_refuses_a_procedure_already_claimed() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let view = desk.claims(&patient_id).await;
    let body = json!({
        "idempotency_key": "create",
        "coverage_id": view["coverages"][0]["coverage_id"],
        "procedure_ids": unclaimed_ids(&view),
    });
    let path = format!("/api/patients/{patient_id}/claims");
    let seeded = desk.count("SELECT COUNT(*) FROM claim").await;
    let first = desk.post(&path, body.clone()).await;
    assert_eq!(first.status, StatusCode::OK);
    let replay = desk.post(&path, body.clone()).await;
    assert_eq!(replay.json(), first.json());
    assert_eq!(desk.count("SELECT COUNT(*) FROM claim").await, seeded + 1);
    let mut second = body.clone();
    second["idempotency_key"] = json!("create-again");
    let duplicate = desk.post(&path, second).await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(duplicate.error(), "procedure_on_active_claim");
    assert_eq!(
        duplicate.message(),
        "That procedure is already on an open claim."
    );
    let mut reused = body;
    reused["procedure_ids"] = json!([unclaimed_ids(&view)[0]]);
    assert_eq!(
        desk.post(&path, reused).await.error(),
        "idempotency_key_reused"
    );
    assert_eq!(desk.count("SELECT COUNT(*) FROM claim").await, seeded + 1);
}

#[tokio::test]
async fn creating_a_claim_names_each_refusal() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let view = desk.claims(&patient_id).await;
    let ids = unclaimed_ids(&view);
    let coverage_id = view["coverages"][0]["coverage_id"].clone();
    let path = format!("/api/patients/{patient_id}/claims");
    let seeded = desk.count("SELECT COUNT(*) FROM claim").await;
    let attempt = |key: &str, coverage: Value, procedures: Value| {
        desk.post(
            &path,
            json!({ "idempotency_key": key, "coverage_id": coverage, "procedure_ids": procedures }),
        )
    };
    let first = ids[0].as_str().unwrap().to_string();
    desk.execute(format!(
        "UPDATE procedure SET status = 'entered_in_error' WHERE id = '{first}'"
    ))
    .await;
    let in_error = attempt("a", coverage_id.clone(), json!([first])).await;
    assert_eq!(in_error.status, StatusCode::CONFLICT);
    assert_eq!(in_error.error(), "procedure_entered_in_error");
    assert_eq!(
        in_error.message(),
        "That procedure was entered in error and cannot be claimed."
    );
    desk.execute(format!(
        "UPDATE procedure SET status = 'completed', fee_cents = NULL WHERE id = '{first}'"
    ))
    .await;
    let no_fee = attempt("b", coverage_id.clone(), json!([first])).await;
    assert_eq!(no_fee.error(), "procedure_has_no_fee");
    assert_eq!(
        no_fee.message(),
        "Set a fee on that procedure before claiming it."
    );
    desk.execute(format!(
        "UPDATE procedure SET fee_cents = 35000 WHERE id = '{first}'"
    ))
    .await;
    desk.execute(
        "DELETE FROM fee WHERE fee_schedule_id = (SELECT id FROM fee_schedule WHERE name = 'Delta PPO allowed')"
            .to_string(),
    )
    .await;
    let no_allowed = attempt("c", coverage_id.clone(), json!([first])).await;
    assert_eq!(no_allowed.error(), "no_allowed_fee");
    assert_eq!(
        no_allowed.message(),
        "The carrier's allowed fees have no fee for that procedure. Add one before claiming it."
    );
    desk.execute("UPDATE coverage SET effective_from = '2999-01-01'".to_string())
        .await;
    let not_in_force = attempt("d", coverage_id.clone(), json!([first])).await;
    assert_eq!(not_in_force.error(), "coverage_not_in_force");
    assert_eq!(
        not_in_force.message(),
        "That coverage is not in force. Choose another coverage or check its dates."
    );
    let unknown_coverage = attempt("e", json!(MISSING), json!([first])).await;
    assert_eq!(unknown_coverage.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_coverage.error(), "unknown_coverage");
    let unknown_procedure = attempt("f", coverage_id.clone(), json!([MISSING])).await;
    assert_eq!(unknown_procedure.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_procedure.error(), "unknown_procedure");
    let other_patient = desk.patient(OTHER_CHART_NUMBER).await;
    let foreign =
        desk.claims(&other_patient).await["unclaimed"][0]["procedures"][0]["procedure_id"].clone();
    let foreign_reply = attempt("g", coverage_id, json!([foreign])).await;
    assert_eq!(foreign_reply.status, StatusCode::NOT_FOUND);
    assert_eq!(foreign_reply.error(), "unknown_procedure");
    let empty = attempt("h", json!(MISSING), json!([])).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(desk.count("SELECT COUNT(*) FROM claim").await, seeded);
}

#[tokio::test]
async fn the_claims_of_an_unknown_patient_are_404_and_a_missing_session_is_401() {
    let desk = desk().await;
    let missing = desk.get(&format!("/api/patients/{MISSING}/claims")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let anonymous = send(
        &desk.app,
        request(
            Method::GET,
            &format!("/api/patients/{MISSING}/claims"),
            None,
            None,
        ),
    )
    .await
    .0;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

fn denied_rows(action: &'static str, permission: &'static str) -> String {
    format!(
        "SELECT COUNT(*) FROM audit_event WHERE action = '{action}' AND outcome = 'denied' \
         AND permission = '{permission}'"
    )
}

async fn denied_count(desk: &Desk, action: &'static str, permission: &'static str) -> i64 {
    let sql = denied_rows(action, permission);
    desk.store
        .call(move |db| db.conn().query_row(&sql, [], |row| row.get(0)).unwrap())
        .await
        .unwrap()
}

async fn install_office_preparers(desk: &Desk) {
    desk.store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO building (id, street, city, region, postal_code, timezone) \
                     VALUES (?1, '2 Lake Street', 'Chicago', 'IL', '60601', 'America/Chicago')",
                    [OTHER_BUILDING],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO office (id, practice_id, building_id, name) \
                     VALUES (?1, ?2, ?3, 'Chicago')",
                    [OTHER_OFFICE, DEMO_PRACTICE_ID, OTHER_BUILDING],
                )
                .unwrap();
            for (user, office) in [
                (OTHER_PREPARER, OTHER_OFFICE),
                (HOME_PREPARER, DEMO_OFFICE_ID),
            ] {
                db.conn()
                    .execute("INSERT INTO user (id, name) VALUES (?1, ?1)", [user])
                    .unwrap();
                db.conn()
                    .execute("INSERT INTO role (id, name) VALUES (?1, ?1)", [user])
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                         VALUES (?1, ?1, ?1, ?2, '2000-01-01')",
                        [user, office],
                    )
                    .unwrap();
                db.conn()
                    .execute(
                        "INSERT INTO role_permission (role_id, permission) \
                         VALUES (?1, 'claim.prepare')",
                        [user],
                    )
                    .unwrap();
            }
        })
        .await
        .unwrap();
}

async fn claim_procedure_offices(desk: &Desk, claim_id: &str) -> Vec<String> {
    let claim_id = claim_id.to_string();
    desk.store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT DISTINCT procedure.office_id FROM claim_line \
                     JOIN procedure ON procedure.id = claim_line.procedure_id \
                     WHERE claim_line.claim_id = ?1 ORDER BY procedure.office_id",
                )
                .unwrap();
            statement
                .query_map([&claim_id], |row| row.get(0))
                .unwrap()
                .map(|row| row.unwrap())
                .collect()
        })
        .await
        .unwrap()
}

async fn journal_lines_for_claim(desk: &Desk, claim_id: &str) -> i64 {
    let claim_id = claim_id.to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM journal_line \
                     WHERE procedure_id IN (SELECT procedure_id FROM claim_line WHERE claim_id = ?1)",
                    [claim_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn journal_lines_for_procedure(desk: &Desk, procedure_id: &str) -> i64 {
    let procedure_id = procedure_id.to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM journal_line WHERE procedure_id = ?1",
                    [procedure_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn journal_lines_at_office(desk: &Desk, office_id: &str) -> i64 {
    let office_id = office_id.to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM journal_line WHERE office_id = ?1",
                    [office_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn move_procedure_office(desk: &Desk, procedure_id: &str, office_id: &str) {
    let procedure_id = procedure_id.to_string();
    let office_id = office_id.to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE procedure SET office_id = ?1 WHERE id = ?2",
                    [office_id, procedure_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn claim_of_procedure(
    desk: &Desk,
    patient_id: &str,
    procedure_id: &str,
    key: &str,
) -> String {
    let view = desk.claims(patient_id).await;
    let reply = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": key,
                "coverage_id": view["coverages"][0]["coverage_id"],
                "procedure_ids": [procedure_id],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    reply.json()["claim_id"].as_str().unwrap().to_string()
}

async fn crown_on_tooth(desk: &Desk, patient_id: &str, tooth: &str) -> String {
    let patient_id = patient_id.to_string();
    let tooth = tooth.to_string();
    let (chart_id, code_id, provider_id, service_date) = desk
        .store
        .call(move |db| {
            let chart_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                    [&patient_id],
                    |row| row.get(0),
                )
                .unwrap();
            let code_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM procedurecode WHERE code = 'DEMO-CRN'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let provider_id: String = db
                .conn()
                .query_row(
                    "SELECT provider_id FROM provider_office WHERE office_id = ?1 \
                     ORDER BY provider_id LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let service_date = local_time::local_today(db, DEMO_OFFICE_ID)
                .unwrap()
                .to_string();
            (chart_id, code_id, provider_id, service_date)
        })
        .await
        .unwrap();
    let dentist = desk.as_user(DENTIST).await;
    let reply = dentist
        .chart_command(
            &chart_id,
            &format!("complete-{tooth}"),
            json!({
                "command": "complete_procedure",
                "input": {
                    "chart_id": chart_id,
                    "procedure_code_id": code_id,
                    "service_date": service_date,
                    "provider_id": provider_id,
                    "office_id": DEMO_OFFICE_ID,
                    "target": {
                        "numbering_system": "universal",
                        "tooth": tooth,
                        "surfaces": null,
                        "region_kind": null,
                        "region": null,
                    },
                    "plan_item_id": null,
                    "material": null,
                    "alloy": null,
                }
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let command_id = reply.json()["command_id"].as_str().unwrap().to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT stream_id FROM chart_event \
                     WHERE command_id = ?1 AND stream_type = 'procedure'",
                    [command_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn every_claim_route_is_403_with_one_denied_row_for_existing_unknown_and_malformed_ids() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let bare = desk.as_user(BARE_USER).await;
    let before = money_rows(&desk).await;
    for (index, id) in [patient_id.as_str(), MISSING, MALFORMED].iter().enumerate() {
        let read = bare.get(&format!("/api/patients/{id}/claims")).await;
        assert_eq!(read.status, StatusCode::FORBIDDEN);
        let create = bare
            .post(
                &format!("/api/patients/{id}/claims"),
                json!({ "idempotency_key": format!("c{index}"), "coverage_id": MISSING, "procedure_ids": [MISSING] }),
            )
            .await;
        assert_eq!(create.status, StatusCode::FORBIDDEN);
    }
    for (index, id) in [claim_id.as_str(), MISSING, MALFORMED].iter().enumerate() {
        let submit = bare.submit(id, &format!("s{index}")).await;
        assert_eq!(submit.status, StatusCode::FORBIDDEN);
        let eob = bare.eob(id, eob_body(&card, &format!("e{index}"))).await;
        assert_eq!(eob.status, StatusCode::FORBIDDEN);
        let close = bare.close(id, &format!("x{index}")).await;
        assert_eq!(close.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(denied_count(&desk, "patient_claims", "claim.view").await, 3);
    assert_eq!(
        denied_count(&desk, "create_claim", "claim.prepare").await,
        3
    );
    assert_eq!(
        denied_count(&desk, "submit_claim_paper", "claim.prepare").await,
        3
    );
    assert_eq!(denied_count(&desk, "post_eob", "claim.adjudicate").await, 3);
    assert_eq!(
        denied_count(&desk, "close_claim", "claim.adjudicate").await,
        3
    );
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn each_claim_permission_gates_its_own_route_and_nothing_else() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let view_only = desk.as_user(VIEW_ONLY).await;
    assert_eq!(
        view_only
            .get(&format!("/api/patients/{patient_id}/claims"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        view_only.submit(&claim_id, "s").await.status,
        StatusCode::FORBIDDEN
    );
    let prepare_only = desk.as_user(PREPARE_ONLY).await;
    assert_eq!(
        prepare_only
            .get(&format!("/api/patients/{patient_id}/claims"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        prepare_only.close(&claim_id, "c").await.status,
        StatusCode::FORBIDDEN
    );
    let before = money_rows(&desk).await;
    let adjudicate_only = desk.as_user(ADJUDICATE_ONLY).await;
    let missing_payment = adjudicate_only.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(missing_payment.status, StatusCode::FORBIDDEN);
    assert_eq!(
        denied_count(&desk, "post_eob", "claim.post_payment").await,
        1
    );
    let payment_only = desk.as_user(POST_PAYMENT_ONLY).await;
    let missing_adjudicate = payment_only.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(missing_adjudicate.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_count(&desk, "post_eob", "claim.adjudicate").await, 1);
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn an_adjudicate_only_user_gets_the_same_403_and_one_denied_row_for_existing_unknown_and_malformed_eobs()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let adjudicate_only = desk.as_user(ADJUDICATE_ONLY).await;
    let before = money_rows(&desk).await;
    let denied_before = denied_count(&desk, "post_eob", "claim.post_payment").await;
    let mut replies = Vec::new();
    for (index, id) in [claim_id.as_str(), MISSING, MALFORMED].iter().enumerate() {
        replies.push(
            adjudicate_only
                .eob(id, eob_body(&card, &format!("e{index}")))
                .await,
        );
    }
    for reply in &replies {
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.body, replies[0].body);
    }
    assert_eq!(
        denied_count(&desk, "post_eob", "claim.post_payment").await,
        denied_before + 3
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn an_eob_before_cutover_refuses_with_a_staff_sentence_and_posts_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    desk.execute("UPDATE practice SET cutover_on = '2999-01-01'".to_string())
        .await;
    let before = money_rows(&desk).await;
    let reply = desk.eob(&claim_id, eob_body(&card, "before-cutover")).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "before_cutover");
    assert_eq!(
        reply.message(),
        "This entry falls before the books start in Prakari, so it can't be posted."
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
}

#[tokio::test]
async fn submitting_a_claim_on_an_imported_chart_refuses_with_a_staff_sentence() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    desk.execute(format!("UPDATE chart SET role = 'imported', name = 'Imported record' WHERE id = (SELECT chart_id FROM claim WHERE id = '{claim_id}')")).await;
    let reply = desk.submit(&claim_id, "submit-imported").await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "imported_chart_is_read_only");
    assert_eq!(
        reply.message(),
        "This chart was imported, so it cannot be changed."
    );
    let status: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT status FROM claim WHERE id = ?1",
                    [claim_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(status, "created");
}

const SCRUB_CHART_NUMBER: &str = "C-1025";
const DENTIST: &str = "01JD0000000000000000000012";

impl Desk {
    async fn claim_of_code(&self, patient_id: &str, key: &str, code: &str) -> String {
        let view = self.claims(patient_id).await;
        let procedure_id = view["unclaimed"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|day| day["procedures"].as_array().unwrap())
            .find(|procedure| procedure["code"] == code)
            .unwrap()["procedure_id"]
            .clone();
        let reply = self
            .post(
                &format!("/api/patients/{patient_id}/claims"),
                json!({
                    "idempotency_key": key,
                    "coverage_id": view["coverages"][0]["coverage_id"],
                    "procedure_ids": [procedure_id],
                }),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()["claim_id"].as_str().unwrap().to_string()
    }

    async fn card_of(&self, patient_id: &str, claim_id: &str) -> Value {
        self.claims(patient_id).await["claims"]
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["claim_id"] == claim_id)
            .unwrap()
            .clone()
    }

    async fn submit_with(&self, claim_id: &str, key: &str, override_reason: Value) -> Reply {
        self.post(
            &format!("/api/claims/{claim_id}/submit"),
            json!({ "idempotency_key": key, "override_reason": override_reason }),
        )
        .await
    }

    async fn chart_of(&self, patient_id: &str) -> String {
        let patient_id = patient_id.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [patient_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn revise_code(
        &self,
        chart_id: &str,
        procedure_id: &str,
        key: &str,
        code: &str,
    ) -> Reply {
        self.post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({
                "idempotency_key": key,
                "commands": [{
                    "command": "revise_procedure",
                    "procedure_id": procedure_id,
                    "code": code,
                    "target": {
                        "numbering_system": "universal",
                        "tooth": "8",
                        "surfaces": null,
                        "region_kind": null,
                        "region": null,
                    },
                    "reason": "Billed under the wrong code",
                }],
            }),
        )
        .await
    }

    async fn revise_tooth(
        &self,
        chart_id: &str,
        procedure_id: &str,
        key: &str,
        tooth: &str,
    ) -> Reply {
        self.post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({
                "idempotency_key": key,
                "commands": [{
                    "command": "revise_procedure",
                    "procedure_id": procedure_id,
                    "target": {
                        "numbering_system": "universal",
                        "tooth": tooth,
                        "surfaces": null,
                        "region_kind": null,
                        "region": null,
                    },
                    "reason": "Charted on the wrong tooth",
                }],
            }),
        )
        .await
    }
}

fn first_line_procedure(card: &Value) -> String {
    card["lines"][0]["procedure_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn a_crown_on_no_tooth_names_the_tooth_on_the_card_and_blocks_submit_without_writing() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(
        card["problems"],
        json!([{
            "code": "tooth_missing",
            "severity": "error",
            "line_number": 1,
            "procedure_id": first_line_procedure(&card),
            "field": "tooth",
            "message": "DEMO-CRN needs a tooth number.",
            "suggested_codes": [],
        }])
    );
    assert_eq!(
        card["allowed_actions"],
        json!(["submit", "attach", "discard"])
    );
    let before = money_rows(&desk).await;
    let refused = desk.submit(&claim_id, "submit").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_scrub_failed");
    assert_eq!(
        refused.message(),
        "This claim cannot be submitted yet. DEMO-CRN needs a tooth number."
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["status"],
        "created"
    );
}

#[tokio::test]
async fn the_dentist_corrects_the_tooth_from_the_draft_and_the_biller_then_submits() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(
        revised.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&revised.body)
    );
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(card["lines"][0]["tooth"], "8");
    assert_eq!(card["problems"], json!([]));
    assert_eq!(card["status"], "created");
    assert_eq!(
        card["allowed_actions"],
        json!(["submit", "attach", "discard"])
    );
    let submitted = desk.submit(&claim_id, "submit").await;
    assert_eq!(submitted.status, StatusCode::OK);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["status"],
        "submitted"
    );
}

#[tokio::test]
async fn the_biller_cannot_correct_a_procedure_and_the_claim_is_untouched() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let before = money_rows(&desk).await;
    let denied = desk
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'revise_procedure' \
             AND outcome = 'denied' AND permission = 'chart.correct_own'"
        )
        .await,
        1
    );
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["lines"][0]["tooth"],
        Value::Null
    );
}

#[tokio::test]
async fn a_code_not_valid_on_the_service_date_is_rejected_and_the_card_suggests_the_valid_code() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-NEXT").await;
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(card["problems"][0]["code"], "code_not_effective");
    assert_eq!(card["problems"][0]["field"], "code");
    assert_eq!(card["problems"][0]["suggested_codes"], json!(["DEMO-OLD"]));
    let refused = desk.submit(&claim_id, "submit").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_scrub_failed");
    assert!(
        refused
            .message()
            .contains("DEMO-NEXT was not a valid code on")
    );
}

#[tokio::test]
async fn a_claim_past_the_filing_limit_needs_a_reason_which_is_stored_and_audited() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-BLD").await;
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(card["problems"][0]["code"], "filing_limit_passed");
    assert_eq!(card["problems"][0]["severity"], "warning");
    assert_eq!(
        card["problems"][0]["message"],
        "The oldest service on this claim is 197 days old, past the plan's 90-day filing limit."
    );
    let refused = desk.submit_with(&claim_id, "no-reason", Value::Null).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_scrub_failed");
    let blank = desk.submit_with(&claim_id, "blank", json!("  ")).await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["status"],
        "created"
    );
    let reason = "Payer portal was down until Friday";
    let accepted = desk.submit_with(&claim_id, "reason", json!(reason)).await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["status"],
        "submitted"
    );
    let stored: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT payload FROM chart_event WHERE stream_id = ?1 AND type = 'submitted'",
                    [claim_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        stored["filing_limit_override"],
        json!({ "days_old": 197, "limit_days": 90, "reason": reason })
    );
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'override_filing_limit' \
             AND outcome = 'success'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn a_reason_with_no_standing_warning_is_accepted_and_not_stored() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.created_claim(&patient_id, "create").await;
    let accepted = desk
        .submit_with(&claim_id, "submit", json!("Not needed"))
        .await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM audit_event WHERE action = 'override_filing_limit'")
            .await,
        0
    );
}

#[tokio::test]
async fn an_error_cannot_be_overridden_by_a_reason() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let refused = desk.submit_with(&claim_id, "submit", json!("I know")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_scrub_failed");
}

#[tokio::test]
async fn correcting_a_procedure_on_a_submitted_claim_is_409_with_the_submitted_claim_sentence() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-BLD").await;
    let accepted = desk
        .submit_with(&claim_id, "submit", json!("Payer portal was down"))
        .await;
    assert_eq!(accepted.status, StatusCode::OK);
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_refused(
        &refused,
        "procedure_on_submitted_claim",
        SUBMITTED_CLAIM_SENTENCE,
    );
}

#[tokio::test]
async fn a_correction_the_draft_cannot_carry_is_409_with_the_claim_sentence_and_changes_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    desk.execute(format!(
        "UPDATE coverage SET effective_to = \
         (SELECT service_date FROM procedure WHERE id = '{procedure_id}') \
         WHERE chart_id = '{chart_id}'"
    ))
    .await;
    let before = money_rows(&desk).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "coverage_not_in_force");
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn a_correction_naming_a_procedure_of_another_chart_is_a_chart_mismatch() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let other = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let other_chart = desk.chart_of(&other).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_tooth(&other_chart, &procedure_id, "revise", "8")
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "chart_mismatch");
}

#[tokio::test]
async fn a_correction_naming_an_unknown_procedure_is_404() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_tooth(&chart_id, MISSING, "revise", "8")
        .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_correction_of_a_procedure_on_no_claim_returns_its_anatomy_warnings() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let view = desk.claims(&patient_id).await;
    let crown = view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|procedure| procedure["code"] == "DEMO-CRN")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist.revise_tooth(&chart_id, &crown, "revise", "8").await;
    assert_eq!(revised.status, StatusCode::OK);
    assert_eq!(revised.json()["warnings"], json!([]));
    let after = desk.claims(&patient_id).await;
    let crown_row = after["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|procedure| procedure["code"] == "DEMO-CRN")
        .unwrap()
        .clone();
    assert_eq!(crown_row["tooth"], "8");
}

#[tokio::test]
async fn the_dentist_swaps_a_code_not_valid_on_the_date_for_its_replacement_and_the_biller_submits()
{
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-NEXT").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist
        .revise_code(&chart_id, &procedure_id, "revise", "DEMO-OLD")
        .await;
    assert_eq!(
        revised.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&revised.body)
    );
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(card["lines"][0]["code"], "DEMO-OLD");
    assert_eq!(card["problems"], json!([]));
    assert_eq!(card["status"], "created");
    let submitted = desk.submit(&claim_id, "submit").await;
    assert_eq!(submitted.status, StatusCode::OK);
}

#[tokio::test]
async fn revising_to_a_code_not_valid_on_the_date_returns_its_staff_sentence_and_changes_nothing() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-CRN").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_code(&chart_id, &procedure_id, "revise", "DEMO-NEXT")
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "code_not_effective");
    assert_eq!(
        refused.message(),
        "That code was not valid on the date of service. Choose a code that was."
    );
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["lines"][0]["code"],
        "DEMO-CRN"
    );
}

#[tokio::test]
async fn the_biller_cannot_revise_a_procedure_code_and_the_claim_is_untouched() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", "DEMO-NEXT").await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let before = money_rows(&desk).await;
    let denied = desk
        .revise_code(&chart_id, &procedure_id, "revise", "DEMO-OLD")
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["lines"][0]["code"],
        "DEMO-NEXT"
    );
}

const MONEY_SENTENCE: &str =
    "That procedure has posted charges or payments. Resolve them before changing it.";
const DRAFT_CLAIM_SENTENCE: &str = "That procedure is on a draft claim, so it can't be undone or marked entered in error. Discard the claim first.";
const SUBMITTED_CLAIM_SENTENCE: &str = "That procedure is on a submitted claim, so it can't be changed until the claim is replaced or closed.";
const BUILDUP: &str = "DEMO-BLD";

impl Desk {
    async fn chart_command(&self, chart_id: &str, key: &str, command: Value) -> Reply {
        self.post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({ "idempotency_key": key, "commands": [command] }),
        )
        .await
    }

    async fn completing_command(&self, procedure_id: &str) -> String {
        let procedure_id = procedure_id.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT command_id FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
                        [procedure_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn unclaimed_procedure(&self, patient_id: &str, code: &str) -> String {
        self.claims(patient_id).await["unclaimed"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|day| day["procedures"].as_array().unwrap())
            .find(|procedure| procedure["code"] == code)
            .unwrap()["procedure_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn undo_completing(&self, chart_id: &str, procedure_id: &str, key: &str) -> Reply {
        let command_id = self.completing_command(procedure_id).await;
        self.chart_command(
            chart_id,
            key,
            json!({ "command": "undo", "undone_command_id": command_id, "reason": "wrong entry" }),
        )
        .await
    }
}

fn state_cause_command(procedure_id: &str) -> Value {
    json!({
        "command": "revise_missing_reason",
        "procedure_id": procedure_id,
        "missing_reason": "periodontal",
        "reason": "operative note",
    })
}

async fn extraction_with_a_cause(desk: &Desk, patient_id: &str) -> (String, String, Desk) {
    desk.execute(format!(
        "UPDATE procedurecode SET chart_effect = 'extraction' WHERE code = '{BUILDUP}'"
    ))
    .await;
    let procedure_id = desk.unclaimed_procedure(patient_id, BUILDUP).await;
    let chart_id = desk.chart_of(patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    (procedure_id, chart_id, dentist)
}

fn assert_refused(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.error(), code);
    assert_eq!(reply.message(), message);
}

#[tokio::test]
async fn undoing_a_billed_extraction_after_its_cause_was_stated_names_the_posted_money() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let (procedure_id, chart_id, dentist) = extraction_with_a_cause(&desk, &patient_id).await;
    let charged = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "charge", "procedure_ids": [procedure_id] }),
        )
        .await;
    assert_eq!(charged.status, StatusCode::OK, "{}", charged.json());
    let stated = dentist
        .chart_command(&chart_id, "cause", state_cause_command(&procedure_id))
        .await;
    assert_eq!(stated.status, StatusCode::OK, "{}", stated.json());
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(&undone, "procedure_has_posted_money", MONEY_SENTENCE);
}

#[tokio::test]
async fn undoing_an_extraction_on_a_submitted_claim_after_its_cause_was_stated_names_the_claim() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let (procedure_id, chart_id, dentist) = extraction_with_a_cause(&desk, &patient_id).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", BUILDUP).await;
    let accepted = desk
        .submit_with(&claim_id, "submit", json!("Payer portal was down"))
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.json());
    let stated = dentist
        .chart_command(&chart_id, "cause", state_cause_command(&procedure_id))
        .await;
    assert_eq!(stated.status, StatusCode::OK, "{}", stated.json());
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(
        &undone,
        "procedure_on_submitted_claim",
        SUBMITTED_CLAIM_SENTENCE,
    );
}

#[tokio::test]
async fn undoing_an_extraction_on_a_draft_claim_after_its_cause_was_stated_names_the_claim() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let (procedure_id, chart_id, dentist) = extraction_with_a_cause(&desk, &patient_id).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", BUILDUP).await;
    let stated = dentist
        .chart_command(&chart_id, "cause", state_cause_command(&procedure_id))
        .await;
    assert_eq!(stated.status, StatusCode::OK, "{}", stated.json());
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(&undone, "procedure_on_draft_claim", DRAFT_CLAIM_SENTENCE);
    let discarded = desk.discard(&claim_id, "discard").await;
    assert_eq!(discarded.status, StatusCode::OK, "{}", discarded.json());
    let enter = dentist
        .chart_command(
            &chart_id,
            "mistake",
            json!({ "command": "enter_in_error", "stream": { "procedure": procedure_id }, "reason": "wrong patient" }),
        )
        .await;
    assert_eq!(enter.status, StatusCode::OK, "{}", enter.json());
}

#[tokio::test]
async fn undoing_a_revised_procedure_that_was_billed_afterwards_names_the_posted_money() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let procedure_id = desk.unclaimed_procedure(&patient_id, BUILDUP).await;
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
    let charged = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "charge", "procedure_ids": [procedure_id] }),
        )
        .await;
    assert_eq!(charged.status, StatusCode::OK, "{}", charged.json());
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(&undone, "procedure_has_posted_money", MONEY_SENTENCE);
}

fn enter_in_error_command(procedure_id: &str) -> Value {
    json!({ "command": "enter_in_error", "stream": { "procedure": procedure_id }, "reason": "wrong patient" })
}

#[tokio::test]
async fn a_procedure_on_a_draft_claim_refuses_enter_in_error_and_undo_with_the_draft_sentence_until_discarded()
 {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", BUILDUP).await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let entered = dentist
        .chart_command(&chart_id, "enter", enter_in_error_command(&procedure_id))
        .await;
    assert_refused(&entered, "procedure_on_draft_claim", DRAFT_CLAIM_SENTENCE);
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(&undone, "procedure_on_draft_claim", DRAFT_CLAIM_SENTENCE);
    let discarded = desk.discard(&claim_id, "discard").await;
    assert_eq!(discarded.status, StatusCode::OK, "{}", discarded.json());
    let accepted = dentist
        .chart_command(
            &chart_id,
            "enter-again",
            enter_in_error_command(&procedure_id),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.json());
}

#[tokio::test]
async fn a_procedure_on_a_submitted_claim_refuses_revise_enter_in_error_and_undo_with_the_submitted_sentence_until_closed()
 {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", BUILDUP).await;
    let submitted = desk
        .submit_with(&claim_id, "submit", json!("Payer portal was down"))
        .await;
    assert_eq!(submitted.status, StatusCode::OK, "{}", submitted.json());
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_refused(
        &revised,
        "procedure_on_submitted_claim",
        SUBMITTED_CLAIM_SENTENCE,
    );
    let entered = dentist
        .chart_command(&chart_id, "enter", enter_in_error_command(&procedure_id))
        .await;
    assert_refused(
        &entered,
        "procedure_on_submitted_claim",
        SUBMITTED_CLAIM_SENTENCE,
    );
    let undone = dentist
        .undo_completing(&chart_id, &procedure_id, "undo")
        .await;
    assert_refused(
        &undone,
        "procedure_on_submitted_claim",
        SUBMITTED_CLAIM_SENTENCE,
    );
    let closed = desk.close(&claim_id, "close").await;
    assert_eq!(closed.status, StatusCode::OK, "{}", closed.json());
    let revised = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise-again", "8")
        .await;
    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
    let accepted = dentist
        .chart_command(
            &chart_id,
            "enter-again",
            enter_in_error_command(&procedure_id),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.json());
}

#[tokio::test]
async fn a_procedure_on_a_draft_claim_can_be_revised() {
    let desk = desk().await;
    let patient_id = desk.patient(SCRUB_CHART_NUMBER).await;
    let claim_id = desk.claim_of_code(&patient_id, "create", BUILDUP).await;
    let procedure_id = first_line_procedure(&desk.card_of(&patient_id, &claim_id).await);
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let revised = dentist
        .revise_tooth(&chart_id, &procedure_id, "revise", "8")
        .await;
    assert_eq!(revised.status, StatusCode::OK, "{}", revised.json());
}

const REJECTION_CODE: &str = "A7:158";
const REJECTION_TEXT: &str = "Subscriber id does not match the payer's file";
const DENIAL_CODE: &str = "CO-16";
const DENIAL_TEXT: &str = "Claim lacks information needed for adjudication";
const APPEAL_DUE_ON: &str = "2026-12-15";

fn reject_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "code": REJECTION_CODE, "text": REJECTION_TEXT })
}

fn deny_body(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "code": DENIAL_CODE,
        "text": DENIAL_TEXT,
        "appeal_due_on": APPEAL_DUE_ON,
    })
}

impl Desk {
    async fn reject(&self, claim_id: &str, body: Value) -> Reply {
        self.post(&format!("/api/claims/{claim_id}/reject"), body)
            .await
    }

    async fn deny(&self, claim_id: &str, body: Value) -> Reply {
        self.post(&format!("/api/claims/{claim_id}/deny"), body)
            .await
    }
}

#[tokio::test]
async fn a_rejected_claim_shows_the_payers_code_and_text_offers_replace_and_close_and_takes_no_eob()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let before = money_rows(&desk).await;
    let rejected = desk.reject(&claim_id, reject_body("reject")).await;
    assert_eq!(rejected.status, StatusCode::OK, "{}", rejected.json());
    assert!(rejected.json()["event_id"].is_string());
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(card["status"], "rejected");
    assert_eq!(
        card["refusal"],
        json!({
            "kind": "rejected",
            "code": REJECTION_CODE,
            "text": REJECTION_TEXT,
            "appeal_due_on": null,
        })
    );
    assert_eq!(card["allowed_actions"], json!(["replace", "close"]));
    let after_rejection = money_rows(&desk).await;
    assert_eq!(after_rejection[..2], before[..2]);
    let eob = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(eob.status, StatusCode::CONFLICT);
    assert_eq!(eob.error(), "claim_already_rejected");
    assert_eq!(
        eob.message(),
        "The payer rejected this claim. Replace it or close it."
    );
    assert_eq!(money_rows(&desk).await, after_rejection);
    let again = desk.reject(&claim_id, reject_body("again")).await;
    assert_eq!(again.error(), "claim_already_rejected");
    assert_eq!(desk.close(&claim_id, "close").await.status, StatusCode::OK);
    let closed = desk.claim_card(&patient_id).await;
    assert_eq!(closed["status"], "closed");
    assert_eq!(closed["refusal"]["code"], REJECTION_CODE);
}

#[tokio::test]
async fn a_denied_claim_shows_code_text_and_appeal_deadline_offers_replace_and_takes_an_eob_on_appeal()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let denied = desk.deny(&claim_id, deny_body("deny")).await;
    assert_eq!(denied.status, StatusCode::OK, "{}", denied.json());
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(card["status"], "denied");
    assert_eq!(
        card["refusal"],
        json!({
            "kind": "denied",
            "code": DENIAL_CODE,
            "text": DENIAL_TEXT,
            "appeal_due_on": APPEAL_DUE_ON,
        })
    );
    assert_eq!(
        card["allowed_actions"],
        json!(["post_eob", "replace", "close"])
    );
    let twice = desk.deny(&claim_id, deny_body("twice")).await;
    assert_eq!(twice.status, StatusCode::CONFLICT);
    assert_eq!(twice.error(), "claim_already_denied");
    assert_eq!(twice.message(), "The payer denied this claim.");
    let posted = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(posted.status, StatusCode::OK, "{}", posted.json());
    let paid = desk.claim_card(&patient_id).await;
    assert_eq!(paid["status"], "closed");
    assert_eq!(paid["refusal"]["code"], DENIAL_CODE);
    assert_eq!(paid["refusal"]["appeal_due_on"], APPEAL_DUE_ON);
}

const NOT_REFUSED: &str = "Only a claim the payer rejected or denied can be replaced.";
const ALREADY_ADJUDICATED: &str = "This claim already has its EOB posted.";
const ALREADY_CLOSED: &str = "This claim is closed.";
const ALREADY_DISCARDED: &str = "This claim was discarded.";

fn replace_key(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

fn claim_named<'a>(view: &'a Value, claim_id: &str) -> &'a Value {
    view["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["claim_id"] == claim_id)
        .unwrap()
}

fn claim_rows(view: &Value) -> usize {
    view["claims"].as_array().unwrap().len()
}

struct AckTransport;

impl ClearinghouseTransport for AckTransport {
    fn send(&self, _message: &OutboundMessage) -> Result<Acknowledgement, TransportError> {
        Ok(Acknowledgement {
            reference: "ACK-1".to_string(),
        })
    }
}

async fn acknowledge(desk: &Desk, claim_id: &str) {
    let claim_id = claim_id.to_string();
    desk.store
        .call(move |db| {
            let request = CommandRequest {
                user_id: DEMO_BILLING_USER_ID,
                idempotency_key: "clearinghouse",
                request_hash: "hash",
            };
            claims::submit_claim_clearinghouse(db, &request, &claim_id).unwrap();
            run_outbox_once(db, &AckTransport).unwrap();
        })
        .await
        .unwrap();
}

async fn fresh_submitted(desk: &Desk, patient_id: &str, key: &str) -> String {
    let claim_id = desk
        .created_claim(patient_id, &format!("{key}-create"))
        .await;
    assert_eq!(
        desk.submit(&claim_id, &format!("{key}-submit"))
            .await
            .status,
        StatusCode::OK
    );
    claim_id
}

async fn claim_events(desk: &Desk) -> i64 {
    desk.count("SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'")
        .await
}

async fn commands(desk: &Desk) -> i64 {
    desk.count("SELECT COUNT(*) FROM command").await
}

#[tokio::test]
async fn replace_refuses_every_state_the_payer_has_not_refused_with_the_staff_sentence() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;

    let draft = desk.created_claim(&patient_id, "draft").await;
    let empty = desk.replace(&draft, replace_key("")).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(empty.error(), "empty_idempotency_key");
    let events = claim_events(&desk).await;
    let written = commands(&desk).await;
    let rows = claim_rows(&desk.claims(&patient_id).await);
    let refused = desk.replace(&draft, replace_key("draft-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_not_refused");
    assert_eq!(refused.message(), NOT_REFUSED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(commands(&desk).await, written);
    assert_eq!(claim_rows(&desk.claims(&patient_id).await), rows);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &draft)["status"],
        "created"
    );
    assert_eq!(
        desk.discard(&draft, "draft-discard").await.status,
        StatusCode::OK
    );

    let submitted = fresh_submitted(&desk, &patient_id, "paper").await;
    let events = claim_events(&desk).await;
    let refused = desk.replace(&submitted, replace_key("paper-replace")).await;
    assert_eq!(refused.error(), "claim_not_refused");
    assert_eq!(refused.message(), NOT_REFUSED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &submitted)["status"],
        "submitted"
    );
    assert_eq!(
        desk.close(&submitted, "paper-close").await.status,
        StatusCode::OK
    );

    let pending = desk.created_claim(&patient_id, "ack").await;
    acknowledge(&desk, &pending).await;
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &pending)["status"],
        "acknowledged"
    );
    let events = claim_events(&desk).await;
    let rows = claim_rows(&desk.claims(&patient_id).await);
    let refused = desk.replace(&pending, replace_key("ack-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_not_refused");
    assert_eq!(refused.message(), NOT_REFUSED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(claim_rows(&desk.claims(&patient_id).await), rows);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &pending)["status"],
        "acknowledged"
    );
    assert_eq!(
        desk.close(&pending, "ack-close").await.status,
        StatusCode::OK
    );

    let partial = fresh_submitted(&desk, &patient_id, "part").await;
    let card = claim_named(&desk.claims(&patient_id).await, &partial).clone();
    assert_eq!(
        desk.eob(
            &partial,
            partial_eob_body(&card, "part-eob", PARTIAL_PAYMENT)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &partial)["status"],
        "adjudicated"
    );
    let events = claim_events(&desk).await;
    let refused = desk.replace(&partial, replace_key("part-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_already_adjudicated");
    assert_eq!(refused.message(), ALREADY_ADJUDICATED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &partial)["status"],
        "adjudicated"
    );
    assert_eq!(
        desk.close(&partial, "part-close").await.status,
        StatusCode::OK
    );

    let shut = fresh_submitted(&desk, &patient_id, "shut").await;
    assert_eq!(desk.close(&shut, "shut-close").await.status, StatusCode::OK);
    let events = claim_events(&desk).await;
    let refused = desk.replace(&shut, replace_key("shut-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_already_closed");
    assert_eq!(refused.message(), ALREADY_CLOSED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &shut)["status"],
        "closed"
    );

    let dropped = desk.created_claim(&patient_id, "drop").await;
    assert_eq!(
        desk.discard(&dropped, "drop-discard").await.status,
        StatusCode::OK
    );
    let events = claim_events(&desk).await;
    let refused = desk.replace(&dropped, replace_key("drop-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_already_discarded");
    assert_eq!(refused.message(), ALREADY_DISCARDED);
    assert_eq!(claim_events(&desk).await, events);
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &dropped)["status"],
        "discarded"
    );

    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{SECONDARY_COVERAGE}', chart_id, insurance_plan_id, subscriber_person_id, \
                'self', 'secondary', '2000-01-01', member_id \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
    let primary = fresh_submitted(&desk, &patient_id, "cob").await;
    let card = claim_named(&desk.claims(&patient_id).await, &primary).clone();
    assert_eq!(
        desk.eob(&primary, eob_body(&card, "cob-eob")).await.status,
        StatusCode::OK
    );
    let view = desk.claims(&patient_id).await;
    let follow_id = view["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["follows_claim_id"] == primary)
        .unwrap()["claim_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(claim_named(&view, &follow_id)["status"], "created");
    let events = claim_events(&desk).await;
    let rows = claim_rows(&view);
    let refused = desk.replace(&follow_id, replace_key("cob-replace")).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_not_refused");
    assert_eq!(refused.message(), NOT_REFUSED);
    assert_eq!(claim_events(&desk).await, events);
    let after = desk.claims(&patient_id).await;
    assert_eq!(claim_rows(&after), rows);
    assert_eq!(claim_named(&after, &follow_id)["status"], "created");

    let events = claim_events(&desk).await;
    let missing = desk.replace(MISSING, replace_key("missing")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.json(), json!({ "error": "not_found" }));
    assert_eq!(claim_events(&desk).await, events);
}

#[tokio::test]
async fn replacing_a_rejected_or_denied_claim_names_it_and_the_resubmission_is_dated_by_the_clock()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let rejected_id = fresh_submitted(&desk, &patient_id, "reject").await;
    assert_eq!(
        desk.reject(&rejected_id, reject_body("reject"))
            .await
            .status,
        StatusCode::OK
    );
    let before = money_rows(&desk).await;
    let replaced = desk
        .replace(&rejected_id, replace_key("replace-rejected"))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.json());
    let new_id = replaced.json()["claim_id"].as_str().unwrap().to_string();
    assert_ne!(new_id, rejected_id);
    let replay = desk
        .replace(&rejected_id, replace_key("replace-rejected"))
        .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json()["claim_id"], new_id);
    let again = desk
        .replace(&rejected_id, replace_key("replace-rejected-again"))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "claim_already_closed");
    assert_eq!(again.message(), ALREADY_CLOSED);
    let view = desk.claims(&patient_id).await;
    let old = claim_named(&view, &rejected_id);
    let fresh = claim_named(&view, &new_id);
    assert_eq!(old["status"], "closed");
    assert_eq!(old["refusal"]["kind"], "rejected");
    assert_eq!(old["refusal"]["code"], REJECTION_CODE);
    assert_eq!(fresh["status"], "created");
    assert_eq!(fresh["replaces_claim_id"], rejected_id);
    assert!(fresh["submitted_at"].is_null());
    assert!(fresh["follows_claim_id"].is_null());
    assert_eq!(
        desk.event_types(&rejected_id).await,
        ["created", "submitted", "rejected", "replaced"]
    );
    assert_eq!(desk.event_types(&new_id).await, ["created"]);
    let after = money_rows(&desk).await;
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
    assert_eq!(after[2], before[2] + 2);
    assert_eq!(after[3], before[3] + 1);
    assert_eq!(
        desk.close(&new_id, "close-rejected-draft").await.status,
        StatusCode::OK
    );

    let denied_id = fresh_submitted(&desk, &patient_id, "deny").await;
    let denied_at =
        claim_named(&desk.claims(&patient_id).await, &denied_id)["submitted_at"].clone();
    assert_eq!(
        desk.deny(&denied_id, deny_body("deny")).await.status,
        StatusCode::OK
    );
    let replaced = desk
        .replace(&denied_id, replace_key("replace-denied"))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.json());
    let corrected = replaced.json()["claim_id"].as_str().unwrap().to_string();
    let drafted_view = desk.claims(&patient_id).await;
    let drafted = claim_named(&drafted_view, &corrected);
    assert_eq!(drafted["status"], "created");
    assert_eq!(drafted["replaces_claim_id"], denied_id);
    assert!(drafted["submitted_at"].is_null());
    assert_eq!(
        desk.submit(&corrected, "resubmit").await.status,
        StatusCode::OK
    );
    let view = desk.claims(&patient_id).await;
    let resubmitted = claim_named(&view, &corrected);
    let recorded = desk.event_recorded_at(&corrected, "submitted").await;
    assert_eq!(resubmitted["submitted_at"], recorded);
    assert_eq!(resubmitted["status"], "submitted");
    assert_eq!(resubmitted["replaces_claim_id"], denied_id);
    assert_eq!(claim_named(&view, &denied_id)["status"], "closed");
    assert_eq!(claim_named(&view, &denied_id)["submitted_at"], denied_at);
    assert_eq!(
        claim_named(&view, &denied_id)["refusal"]["code"],
        DENIAL_CODE
    );
    assert_eq!(
        claim_named(&view, &denied_id)["refusal"]["text"],
        DENIAL_TEXT
    );
    assert_eq!(
        desk.event_types(&denied_id).await,
        ["created", "submitted", "denied", "replaced"]
    );
    assert_eq!(desk.event_types(&corrected).await, ["created", "submitted"]);
}

#[tokio::test]
async fn replacing_needs_claim_prepare_and_claim_adjudicate_is_not_enough() {
    let desk = desk().await;
    install_office_preparers(&desk).await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = fresh_submitted(&desk, &patient_id, "prep").await;
    assert_eq!(
        claim_procedure_offices(&desk, &claim_id).await,
        vec![DEMO_OFFICE_ID.to_string()]
    );
    assert!(journal_lines_for_claim(&desk, &claim_id).await > 0);
    assert_eq!(
        desk.deny(&claim_id, deny_body("deny")).await.status,
        StatusCode::OK
    );
    let adjudicate_only = desk.as_user(ADJUDICATE_ONLY).await;
    let refused = adjudicate_only
        .replace(&claim_id, replace_key("no-prepare"))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.json(), json!({ "error": "forbidden" }));
    assert_eq!(
        denied_count(&desk, "replace_claim", "claim.prepare").await,
        1
    );
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &claim_id)["status"],
        "denied"
    );
    let other_office = desk.as_user(OTHER_PREPARER).await;
    let refused = other_office
        .replace(&claim_id, replace_key("other-office"))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.json(), json!({ "error": "forbidden" }));
    assert_eq!(
        denied_count(&desk, "replace_claim", "claim.prepare").await,
        2
    );
    let denied_view = desk.claims(&patient_id).await;
    let still_denied = claim_named(&denied_view, &claim_id);
    assert_eq!(still_denied["status"], "denied");
    assert_eq!(
        still_denied["allowed_actions"],
        json!(["post_eob", "replace", "close"])
    );
    let home = desk.as_user(HOME_PREPARER).await;
    let replaced = home.replace(&claim_id, replace_key("prepare")).await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.json());
    let created = replaced.json();
    let new_id = created["claim_id"].as_str().unwrap();
    let prepared = desk.claims(&patient_id).await;
    assert_eq!(
        claim_named(&prepared, new_id)["replaces_claim_id"],
        claim_id
    );
}

#[tokio::test]
async fn replacing_an_uncharged_claim_still_checks_the_procedure_office() {
    let desk = desk().await;
    install_office_preparers(&desk).await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let procedure_id = crown_on_tooth(&desk, &patient_id, "19").await;
    assert_eq!(journal_lines_for_procedure(&desk, &procedure_id).await, 0);
    assert!(journal_lines_at_office(&desk, DEMO_OFFICE_ID).await > 0);
    let claim_id = claim_of_procedure(&desk, &patient_id, &procedure_id, "uncharged").await;
    assert_eq!(
        desk.submit(&claim_id, "uncharged-submit").await.status,
        StatusCode::OK
    );
    assert_eq!(
        desk.deny(&claim_id, deny_body("uncharged-deny"))
            .await
            .status,
        StatusCode::OK
    );
    move_procedure_office(&desk, &procedure_id, OTHER_OFFICE).await;
    assert_eq!(
        claim_procedure_offices(&desk, &claim_id).await,
        vec![OTHER_OFFICE.to_string()]
    );
    assert_eq!(journal_lines_for_procedure(&desk, &procedure_id).await, 0);
    assert!(journal_lines_at_office(&desk, DEMO_OFFICE_ID).await > 0);
    let demo_office = desk.as_user(HOME_PREPARER).await;
    let refused = demo_office
        .replace(&claim_id, replace_key("journal-office"))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.json(), json!({ "error": "forbidden" }));
    assert_eq!(
        denied_count(&desk, "replace_claim", "claim.prepare").await,
        1
    );
    assert_eq!(
        claim_named(&desk.claims(&patient_id).await, &claim_id)["status"],
        "denied"
    );
    assert_eq!(journal_lines_for_procedure(&desk, &procedure_id).await, 0);
    let procedure_office = desk.as_user(OTHER_PREPARER).await;
    let replaced = procedure_office
        .replace(&claim_id, replace_key("procedure-office"))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.json());
    let created = replaced.json();
    let new_id = created["claim_id"].as_str().unwrap();
    let prepared = desk.claims(&patient_id).await;
    assert_eq!(
        claim_named(&prepared, new_id)["replaces_claim_id"],
        claim_id
    );
    assert_eq!(journal_lines_for_procedure(&desk, &procedure_id).await, 0);
    assert_eq!(
        claim_procedure_offices(&desk, &claim_id).await,
        vec![OTHER_OFFICE.to_string()]
    );
}

#[tokio::test]
async fn the_refusal_routes_answer_a_bad_body_a_bad_date_and_blank_words_with_their_own_sentences()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let before = money_rows(&desk).await;
    let mut extra = deny_body("extra");
    extra["unexpected"] = json!(true);
    let mut no_date = deny_body("no-date");
    no_date.as_object_mut().unwrap().remove("appeal_due_on");
    let mut bad_date = deny_body("bad-date");
    bad_date["appeal_due_on"] = json!("2026-02-30");
    let mut no_key = deny_body("");
    no_key["idempotency_key"] = json!("");
    for (body, status, error) in [
        (extra, StatusCode::BAD_REQUEST, "malformed_body"),
        (no_date, StatusCode::BAD_REQUEST, "malformed_body"),
        (bad_date, StatusCode::BAD_REQUEST, "invalid_date"),
        (no_key, StatusCode::BAD_REQUEST, "empty_idempotency_key"),
    ] {
        let reply = desk.deny(&claim_id, body).await;
        assert_eq!(reply.status, status);
        assert_eq!(reply.error(), error);
    }
    let mut unknown_field = reject_body("unknown");
    unknown_field["appeal_due_on"] = json!(APPEAL_DUE_ON);
    let reply = desk.reject(&claim_id, unknown_field).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.error(), "malformed_body");
    for (field, value, error, message) in [
        (
            "code",
            "  ",
            "refusal_code_required",
            "Enter the payer's code.",
        ),
        (
            "text",
            "",
            "refusal_text_required",
            "Enter the payer's reason.",
        ),
    ] {
        let mut denial = deny_body(&format!("denial-{field}"));
        denial[field] = json!(value);
        let reply = desk.deny(&claim_id, denial).await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(reply.error(), error);
        assert_eq!(reply.message(), message);
        let mut rejection = reject_body(&format!("rejection-{field}"));
        rejection[field] = json!(value);
        let reply = desk.reject(&claim_id, rejection).await;
        assert_eq!(reply.error(), error);
    }
    let mut sentinel = deny_body("sentinel");
    sentinel["appeal_due_on"] = json!("0001-01-01");
    let reply = desk.deny(&claim_id, sentinel).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "appeal_deadline_required");
    assert_eq!(reply.message(), "Enter the appeal deadline.");
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    assert_eq!(money_rows(&desk).await, before);
}

#[tokio::test]
async fn rejecting_needs_claim_prepare_and_denying_needs_claim_adjudicate_and_nothing_else() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let adjudicate_only = desk.as_user(ADJUDICATE_ONLY).await;
    let prepare_only = desk.as_user(PREPARE_ONLY).await;
    assert_eq!(
        adjudicate_only
            .reject(&claim_id, reject_body("reject"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        prepare_only.deny(&claim_id, deny_body("deny")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        denied_count(&desk, "reject_claim", "claim.prepare").await,
        1
    );
    assert_eq!(
        denied_count(&desk, "deny_claim", "claim.adjudicate").await,
        1
    );
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    assert_eq!(
        prepare_only
            .reject(&claim_id, reject_body("reject-ok"))
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn an_unknown_claim_is_404_on_the_refusal_routes_for_a_user_who_may_use_them() {
    let desk = desk().await;
    let reject = desk.reject(MISSING, reject_body("reject")).await;
    assert_eq!(reject.status, StatusCode::NOT_FOUND);
    let deny = desk.deny(MISSING, deny_body("deny")).await;
    assert_eq!(deny.status, StatusCode::NOT_FOUND);
}

fn partial_eob_body(card: &Value, key: &str, parts: [(&str, [i64; 4]); 2]) -> Value {
    let lines: Vec<Value> = card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let [write_off, paid, patient, open] = parts
                .iter()
                .find(|(code, _)| line["code"] == *code)
                .unwrap()
                .1;
            json!({
                "procedure_id": line["procedure_id"],
                "allowed_cents": line["allowed_cents"],
                "write_off_cents": write_off,
                "paid_cents": paid,
                "patient_cents": patient,
                "open_cents": open,
            })
        })
        .collect();
    json!({
        "idempotency_key": key,
        "office_id": DEMO_OFFICE_ID,
        "method": "check",
        "lines": lines,
    })
}

fn line_of<'a>(card: &'a Value, code: &str) -> &'a Value {
    card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["code"] == code)
        .unwrap()
}

const PARTIAL_PAYMENT: [(&str, [i64; 4]); 2] = [
    ("DEMO-CRN", [27_000, 30_000, 20_000, 68_000]),
    ("DEMO-BLD", [6_500, 10_000, 10_000, 8_500]),
];

#[tokio::test]
async fn a_partial_eob_leaves_the_balance_open_with_the_payer_until_a_second_eob_closes_the_claim()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let posted = desk
        .eob(
            &claim_id,
            partial_eob_body(&card, "partial", PARTIAL_PAYMENT),
        )
        .await;
    assert_eq!(posted.status, StatusCode::OK);
    assert_eq!(posted.json()["paid_cents"], 40_000);
    assert_eq!(posted.json()["patient_cents"], 30_000);
    let open = desk.claim_card(&patient_id).await;
    assert_eq!(open["status"], "adjudicated");
    assert_eq!(
        open["allowed_actions"],
        json!(["post_eob", "close", "unpost_payment"])
    );
    assert_eq!(line_of(&open, "DEMO-CRN")["open_cents"], 68_000);
    assert_eq!(line_of(&open, "DEMO-BLD")["open_cents"], 8_500);
    assert_eq!(line_of(&open, "DEMO-CRN")["expected_cents"], Value::Null);
    assert_eq!(
        line_of(&open, "DEMO-CRN")["expected_basis"],
        json!({"kind": "unknown", "note": "The plan's deductible, coinsurance or annual max is not on file."})
    );
    assert_eq!(
        line_of(&open, "DEMO-CRN")["eob"],
        json!({
            "allowed": 118_000,
            "write_off": 27_000,
            "paid": 30_000,
            "patient": 20_000,
            "reason_codes": [],
        })
    );
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], 106_500);
    assert_eq!(ledger["patient_due_cents"], 30_000);
    assert_eq!(ledger["insurance_pending_cents"], 76_500);
    assert_eq!(ledger["pending_claims"].as_array().unwrap().len(), 1);
    let before = money_rows(&desk).await;
    let again = desk
        .eob(
            &claim_id,
            partial_eob_body(&card, "partial-again", PARTIAL_PAYMENT),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "eob_does_not_balance");
    assert_eq!(money_rows(&desk).await, before);
    let remainder = [
        ("DEMO-CRN", [0, 68_000, 0, 0]),
        ("DEMO-BLD", [0, 8_500, 0, 0]),
    ];
    let closed = desk
        .eob(&claim_id, partial_eob_body(&card, "remainder", remainder))
        .await;
    assert_eq!(closed.status, StatusCode::OK);
    assert_eq!(closed.json()["paid_cents"], 76_500);
    let after = desk.claim_card(&patient_id).await;
    assert_eq!(after["status"], "closed");
    assert_eq!(after["allowed_actions"], json!(["unpost_payment"]));
    assert_eq!(line_of(&after, "DEMO-CRN")["open_cents"], 0);
    let settled = desk.ledger(&patient_id).await;
    assert_eq!(settled["balance_cents"], 30_000);
    assert_eq!(settled["patient_due_cents"], 30_000);
    assert_eq!(settled["insurance_pending_cents"], 0);
    assert_eq!(settled["pending_claims"], json!([]));
}

#[tokio::test]
async fn a_negative_open_amount_is_refused_and_closing_with_an_amount_open_leaves_it_to_the_patient()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let negative = [
        ("DEMO-CRN", [27_000, 30_000, 20_000, 68_000]),
        ("DEMO-BLD", [6_500, 14_251, 14_250, -1]),
    ];
    let refused = desk
        .eob(&claim_id, partial_eob_body(&card, "negative", negative))
        .await;
    assert_eq!(refused.error(), "eob_amount_negative");
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");
    desk.eob(
        &claim_id,
        partial_eob_body(&card, "partial", PARTIAL_PAYMENT),
    )
    .await;
    assert_eq!(desk.close(&claim_id, "close").await.status, StatusCode::OK);
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], 106_500);
    assert_eq!(ledger["patient_due_cents"], 106_500);
    assert_eq!(ledger["insurance_pending_cents"], 0);
}

const UNDERPAYMENT: [(&str, [i64; 4]); 2] = [
    ("DEMO-CRN", [27_000, 54_750, 59_000, 4_250]),
    ("DEMO-BLD", [6_500, 14_250, 14_250, 0]),
];

async fn plan_with_a_known_fifty_percent_coinsurance(desk: &Desk) {
    desk.store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE insurance_plan SET deductible_kind = 'amount', deductible_cents = 0, \
                     coinsurance_kind = 'percent', coinsurance_percent = 50, \
                     annual_max_kind = 'unlimited', annual_max_cents = NULL",
                    [],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_claim_paid_under_its_expected_amount_is_listed_on_the_payer_variance_report_and_stays_adjudicated()
 {
    let desk = desk().await;
    plan_with_a_known_fifty_percent_coinsurance(&desk).await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(line_of(&card, "DEMO-CRN")["expected_cents"], 59_000);
    assert_eq!(line_of(&card, "DEMO-BLD")["expected_cents"], 14_250);
    for code in ["DEMO-CRN", "DEMO-BLD"] {
        assert_eq!(
            line_of(&card, code)["expected_basis"],
            json!({"kind": "estimate", "note": "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides."})
        );
    }
    let empty = desk.get("/api/reports/payer_variance").await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.json()["rows"], json!([]));
    let posted = desk
        .eob(
            &claim_id,
            partial_eob_body(&card, "underpaid", UNDERPAYMENT),
        )
        .await;
    assert_eq!(posted.status, StatusCode::OK);
    assert_eq!(posted.json()["paid_cents"], 69_000);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "adjudicated");
    let report = desk.get("/api/reports/payer_variance").await;
    assert_eq!(report.status, StatusCode::OK);
    let body = report.json();
    assert_eq!(body["name"], "payer_variance");
    assert_eq!(body["period"], Value::Null);
    let columns: Vec<(&str, &str, bool)> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| {
            (
                column["key"].as_str().unwrap(),
                column["kind"].as_str().unwrap(),
                column["phi"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("patient", "text", true),
            ("claim", "text", false),
            ("carrier", "text", false),
            ("plan", "text", false),
            ("schedule", "text", false),
            ("codes", "text", false),
            ("expected", "money", false),
            ("paid", "money", false),
            ("short", "money", false),
        ]
    );
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], claim_id);
    assert_eq!(rows[0]["patient_id"], patient_id);
    let cells = rows[0]["cells"].as_array().unwrap();
    assert_eq!(cells[1], claim_id);
    assert_eq!(cells[5], "DEMO-CRN, DEMO-BLD");
    assert_eq!(cells[6..], [json!(73_250), json!(69_000), json!(4_250)]);
    assert!(cells[2].is_string() && cells[3].is_string() && cells[4].is_string());
}

#[tokio::test]
async fn a_claim_closed_by_hand_leaves_the_payer_variance_report() {
    let desk = desk().await;
    plan_with_a_known_fifty_percent_coinsurance(&desk).await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    desk.eob(
        &claim_id,
        partial_eob_body(&card, "underpaid", UNDERPAYMENT),
    )
    .await;
    let listed = desk.get("/api/reports/payer_variance").await.json();
    assert_eq!(listed["rows"].as_array().unwrap().len(), 1);
    assert_eq!(desk.close(&claim_id, "close").await.status, StatusCode::OK);
    let after = desk.get("/api/reports/payer_variance").await.json();
    assert_eq!(after["rows"], json!([]));
}

#[tokio::test]
async fn an_eob_that_moves_no_money_on_a_claim_with_an_amount_open_is_refused_by_name() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let posted = desk
        .eob(
            &claim_id,
            partial_eob_body(&card, "partial", PARTIAL_PAYMENT),
        )
        .await;
    assert_eq!(posted.status, StatusCode::OK);
    let before = money_rows(&desk).await;
    let nothing = desk
        .eob(
            &claim_id,
            partial_eob_body(
                &card,
                "nothing",
                [
                    ("DEMO-CRN", [0, 0, 0, 68_000]),
                    ("DEMO-BLD", [0, 0, 0, 8_500]),
                ],
            ),
        )
        .await;
    assert_eq!(nothing.status, StatusCode::CONFLICT);
    assert_eq!(nothing.error(), "eob_changes_nothing");
    assert_eq!(
        nothing.message(),
        "This EOB moves no money, so it would change nothing. Enter what the payer paid or wrote off, enter the rest as the patient's share, or close the claim."
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "adjudicated");
}

#[tokio::test]
async fn the_payer_variance_report_needs_claim_view_and_is_not_found_without_it() {
    let desk = desk().await;
    plan_with_a_known_fifty_percent_coinsurance(&desk).await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    desk.eob(
        &claim_id,
        partial_eob_body(&card, "underpaid", UNDERPAYMENT),
    )
    .await;
    let viewer = desk.as_user(VIEW_ONLY).await;
    let seen = viewer.get("/api/reports/payer_variance").await;
    assert_eq!(seen.status, StatusCode::OK);
    assert_eq!(seen.json()["rows"].as_array().unwrap().len(), 1);
    let index = viewer.get("/api/reports").await.json();
    let entries = index.as_array().unwrap();
    let named = |name: &str| entries.iter().find(|entry| entry["name"] == name);
    let variance = json!({
        "name": "payer_variance",
        "key": "v",
        "title": "Payer variance",
        "group": "worklist",
        "default_period": null,
        "filters": [],
        "required_filters": [],
        "group_by": [],
    });
    let denials = json!({
        "name": "denials",
        "key": "d",
        "title": "Denials",
        "group": "worklist",
        "default_period": null,
        "filters": ["group_by"],
        "required_filters": [],
        "group_by": [{"value": "reason", "label": "By reason"}],
    });
    assert_eq!(named("payer_variance"), Some(&variance));
    assert_eq!(named("denials"), Some(&denials));
    assert_eq!(named("production"), None);
    let bare = desk.as_user(BARE_USER).await;
    let hidden = bare.get("/api/reports/payer_variance").await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(bare.get("/api/reports").await.json(), json!([]));
}

#[tokio::test]
async fn a_denied_claim_is_on_the_denials_report_until_paid_on_appeal_and_still_counted_by_reason()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    assert_eq!(
        desk.deny(&claim_id, deny_body("deny")).await.status,
        StatusCode::OK
    );
    let listed = desk.get("/api/reports/denials").await;
    assert_eq!(listed.status, StatusCode::OK);
    let body = listed.json();
    assert_eq!(body["name"], "denials");
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], claim_id);
    assert_eq!(rows[0]["patient_id"], patient_id);
    let cells = rows[0]["cells"].as_array().unwrap();
    assert_eq!(cells[1], claim_id);
    assert_eq!(cells[4], "Denied");
    assert_eq!(cells[6], DENIAL_CODE);
    assert_eq!(cells[7], DENIAL_TEXT);
    assert_eq!(cells[9], APPEAL_DUE_ON);
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        desk.get("/api/reports/denials").await.json()["rows"],
        json!([])
    );
    let counted = desk
        .get("/api/reports/denials?group_by=reason")
        .await
        .json();
    assert_eq!(counted["rows"][0]["cells"], json!([DENIAL_CODE, 1]));
    let reason_drill = counted["rows"][0]["drill"].as_str().unwrap();
    let behind = desk
        .get(&format!("/api/reports/denials?drill={reason_drill}"))
        .await
        .json();
    assert_eq!(behind["rows"][0]["key"], claim_id);
    assert_eq!(behind["rows"][0]["cells"][5], "Closed");
    let bare = desk.as_user(BARE_USER).await;
    assert_eq!(
        bare.get("/api/reports/denials").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        desk.get("/api/reports/denials?group_by=carrier")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}

const SECONDARY_COVERAGE: &str = "01JD0000000000000000009980";

#[tokio::test]
async fn a_posted_eob_for_a_patient_with_a_secondary_coverage_lists_the_follow_claim_with_its_link()
{
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{SECONDARY_COVERAGE}', chart_id, insurance_plan_id, subscriber_person_id, \
                'self', 'secondary', '2000-01-01', member_id \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let posted = desk.eob(&claim_id, eob_body(&card, "eob")).await;
    assert_eq!(posted.status, StatusCode::OK);
    let view = desk.claims(&patient_id).await;
    let cards = view["claims"].as_array().unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0]["claim_id"], claim_id);
    assert_eq!(cards[1]["follows_claim_id"], claim_id);
    let follow = &cards[1];
    let first = &cards[0];
    assert_eq!(first["claim_id"], claim_id);
    assert_eq!(first["status"], "closed");
    assert_eq!(first["follows_claim_id"], Value::Null);
    assert_eq!(follow["status"], "created");
    assert_eq!(follow["follows_claim_id"], claim_id);
    assert_eq!(follow["fee_cents"], 106_750);
    assert_eq!(
        follow["allowed_actions"],
        json!(["submit", "close", "attach"])
    );
    for line in follow["lines"].as_array().unwrap() {
        assert_eq!(
            line["expected_basis"],
            json!({"kind": "unknown", "note": "A second payer's share is not figured; no coordination method is on file."})
        );
    }
    let follow_id = follow["claim_id"].as_str().unwrap().to_string();
    assert_eq!(
        desk.submit(&follow_id, "submit-follow").await.status,
        StatusCode::OK
    );
    let submitted_follow = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["claim_id"] == follow_id)
        .unwrap()
        .clone();
    assert_eq!(
        submitted_follow["allowed_actions"],
        json!(["reject", "deny", "post_eob", "close"])
    );
    let held = desk.ledger(&patient_id).await;
    assert_eq!(held["balance_cents"], 106_750);
    assert_eq!(held["patient_due_cents"], 0);
    assert_eq!(held["insurance_pending_cents"], 73_250);
    assert_eq!(held["write_off_pending_cents"], 33_500);
    let lines: Vec<Value> = follow["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let (write_off, paid, patient) = match line["code"].as_str().unwrap() {
                "DEMO-CRN" => (27_000, 29_500, 29_500),
                _ => (6_500, 7_125, 7_125),
            };
            json!({
                "procedure_id": line["procedure_id"],
                "allowed_cents": line["allowed_cents"],
                "write_off_cents": write_off,
                "paid_cents": paid,
                "patient_cents": patient,
                "reason_codes": [],
            })
        })
        .collect();
    let posted_follow = desk
        .eob(
            &follow_id,
            json!({
                "idempotency_key": "follow-eob",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": lines,
            }),
        )
        .await;
    assert_eq!(posted_follow.status, StatusCode::OK);
    let settled = desk.ledger(&patient_id).await;
    assert_eq!(settled["balance_cents"], 36_625);
    assert_eq!(settled["patient_due_cents"], 36_625);
    assert_eq!(settled["insurance_pending_cents"], 0);
    assert_eq!(settled["write_off_pending_cents"], 0);
    assert_eq!(settled["pending_claims"], json!([]));
}

#[tokio::test]
async fn a_single_payer_eob_leaves_no_write_off_pending() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], PATIENT_CENTS);
    assert_eq!(ledger["patient_due_cents"], PATIENT_CENTS);
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["write_off_pending_cents"], 0);
}

#[tokio::test]
async fn an_aetna_payment_above_the_follow_fee_is_refused_and_the_ledger_stays_at_step_two() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{SECONDARY_COVERAGE}', chart_id, insurance_plan_id, subscriber_person_id, \
                'self', 'secondary', '2000-01-01', member_id \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );
    let follow_id = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["follows_claim_id"] == claim_id)
        .unwrap()["claim_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        desk.submit(&follow_id, "submit-follow").await.status,
        StatusCode::OK
    );
    let follow = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["claim_id"] == follow_id)
        .unwrap()
        .clone();
    let lines: Vec<Value> = follow["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let (write_off, paid, patient) = match line["code"].as_str().unwrap() {
                "DEMO-CRN" => (0, 86_001, 0),
                _ => (0, 20_750, 0),
            };
            json!({
                "procedure_id": line["procedure_id"],
                "allowed_cents": line["allowed_cents"],
                "write_off_cents": write_off,
                "paid_cents": paid,
                "patient_cents": patient,
                "reason_codes": [],
            })
        })
        .collect();
    let before = desk.ledger(&patient_id).await;
    let refused = desk
        .eob(
            &follow_id,
            json!({
                "idempotency_key": "over-fee",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": lines,
            }),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "eob_does_not_balance");
    assert_eq!(
        refused.message(),
        "DEMO-CRN: write-off, paid and patient add up to $860.01 but the fee is $860.00"
    );
    assert_eq!(desk.ledger(&patient_id).await, before);
    assert_eq!(
        desk.claims(&patient_id).await["claims"]
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["claim_id"] == follow_id)
            .unwrap()["status"],
        "submitted"
    );
}

const CLINICIAN: &str = "01JD0000000000000000000012";
const AETNA_COVERAGE: &str = "01JD0000000000000000009981";

#[tokio::test]
async fn a_follow_claim_payload_names_billed_and_held_cents_and_the_primary_names_aetna() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let aetna_plan: String = desk
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT plan.id FROM insurance_plan plan \
                     JOIN carrier ON carrier.id = plan.carrier_id \
                     WHERE carrier.name = 'Aetna' AND plan.name = 'PPO'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{AETNA_COVERAGE}', chart_id, '{aetna_plan}', subscriber_person_id, \
                'self', 'secondary', '2000-01-01', 'AETNA-MEMBER' \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );
    let cards = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(cards.len(), 2);
    let primary = &cards[0];
    let follow = &cards[1];
    assert_eq!(primary["claim_id"], claim_id);
    assert_eq!(primary["carrier"], "Delta");
    assert_eq!(primary["follows_claim_id"], Value::Null);
    assert_eq!(primary["replaces_claim_id"], Value::Null);
    assert_eq!(primary["next_carrier"], "Aetna");
    assert_eq!(primary["held_write_off_cents"], 33_500);
    assert_eq!(primary["refused_on"], Value::Null);
    let primary_lines = primary["lines"].as_array().unwrap();
    assert_eq!(primary_lines.len(), 2);
    for line in primary_lines {
        assert_eq!(line["billed_cents"], Value::Null);
        assert_eq!(line["held_write_off_cents"], Value::Null);
    }
    assert_eq!(follow["follows_claim_id"], claim_id);
    assert_eq!(follow["replaces_claim_id"], Value::Null);
    assert_eq!(follow["carrier"], "Aetna");
    assert_eq!(follow["next_carrier"], Value::Null);
    assert_eq!(follow["held_write_off_cents"], 33_500);
    assert_eq!(follow["refused_on"], Value::Null);
    let line_of = |code: &str| {
        follow["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == code)
            .unwrap()
    };
    let crown = line_of("DEMO-CRN");
    let buildup = line_of("DEMO-BLD");
    assert_eq!(crown["fee_cents"], 86_000);
    assert_eq!(crown["billed_cents"], 59_000);
    assert_eq!(crown["held_write_off_cents"], 27_000);
    assert_eq!(crown["allowed_cents"], 145_000);
    assert_eq!(buildup["fee_cents"], 20_750);
    assert_eq!(buildup["billed_cents"], 14_250);
    assert_eq!(buildup["held_write_off_cents"], 6_500);
    assert_eq!(buildup["allowed_cents"], 35_000);
    let money = desk.chart_money(&patient_id).await;
    assert_eq!(
        money,
        json!({
            "balance_cents": 106_750,
            "patient_due_cents": 0,
            "insurance_estimate_cents": 0,
            "write_off_estimate_cents": 0,
            "insurance_pending_cents": 73_250,
            "write_off_pending_cents": 33_500
        })
    );
}

#[tokio::test]
async fn a_follow_closed_after_an_eob_with_a_zero_write_off_holds_nothing_on_either_card() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    add_aetna_secondary(&desk, &patient_id).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );
    let follow_id = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["follows_claim_id"] == claim_id)
        .unwrap()["claim_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        desk.submit(&follow_id, "submit-follow").await.status,
        StatusCode::OK
    );
    let follow = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["claim_id"] == follow_id)
        .unwrap()
        .clone();
    let lines: Vec<Value> = follow["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let fee = line["fee_cents"].as_i64().unwrap();
            let paid = fee / 2;
            json!({
                "procedure_id": line["procedure_id"],
                "allowed_cents": line["allowed_cents"],
                "write_off_cents": 0,
                "paid_cents": paid,
                "patient_cents": fee - paid,
                "reason_codes": [],
            })
        })
        .collect();
    assert_eq!(
        desk.eob(
            &follow_id,
            json!({
                "idempotency_key": "zero-write-off",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": lines,
            }),
        )
        .await
        .status,
        StatusCode::OK
    );
    let cards = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .clone();
    let primary = cards
        .iter()
        .find(|card| card["claim_id"] == claim_id)
        .unwrap();
    let closed_follow = cards
        .iter()
        .find(|card| card["claim_id"] == follow_id)
        .unwrap();
    assert_eq!(primary["status"], "closed");
    assert_eq!(closed_follow["status"], "closed");
    assert_eq!(primary["held_write_off_cents"], 0);
    assert_eq!(closed_follow["held_write_off_cents"], 0);
    let eob_write_off = |card: &Value, code: &str| {
        card["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == code)
            .unwrap()["eob"]["write_off"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(eob_write_off(closed_follow, "DEMO-CRN"), 0);
    assert_eq!(eob_write_off(closed_follow, "DEMO-BLD"), 0);
    let crown_write_off = eob_write_off(primary, "DEMO-CRN");
    let buildup_write_off = eob_write_off(primary, "DEMO-BLD");
    assert_eq!(crown_write_off, 27_000);
    assert_eq!(buildup_write_off, 6_500);
    assert_ne!(crown_write_off, buildup_write_off);
    let debits: i64 = desk
        .store
        .call({
            let claim_id = claim_id.clone();
            let follow_id = follow_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT COUNT(*) FROM journal_line line \
                         JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = 'standing' \
                         JOIN account ON account.id = line.account_id AND account.role = 'contractual_write_off' \
                         WHERE line.debit_cents > 0 AND (line.claim_id = ?1 OR line.claim_id = ?2)",
                        [&claim_id, &follow_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(debits, 0);
    assert_eq!(desk.ledger(&patient_id).await["write_off_pending_cents"], 0);
    let procedure_id = |card: &Value, code: &str| {
        card["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == code)
            .unwrap()["procedure_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let crown_id = procedure_id(closed_follow, "DEMO-CRN");
    let buildup_id = procedure_id(closed_follow, "DEMO-BLD");
    assert_ne!(crown_id, buildup_id);
    desk.execute(format!(
        "UPDATE claim_line SET write_off_cents = write_off_cents + {crown_write_off}, \
                patient_cents = patient_cents - {crown_write_off} \
         WHERE claim_id = '{follow_id}' AND procedure_id = '{crown_id}' \
           AND write_off_cents = 0 AND patient_cents >= {crown_write_off}"
    ))
    .await;
    desk.execute(format!(
        "UPDATE claim_line SET write_off_cents = write_off_cents + {buildup_write_off}, \
                patient_cents = patient_cents - {buildup_write_off} \
         WHERE claim_id = '{follow_id}' AND procedure_id = '{buildup_id}' \
           AND write_off_cents = 0 AND patient_cents >= {buildup_write_off}"
    ))
    .await;
    let after = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .clone();
    let primary = after
        .iter()
        .find(|card| card["claim_id"] == claim_id)
        .unwrap();
    let closed_follow = after
        .iter()
        .find(|card| card["claim_id"] == follow_id)
        .unwrap();
    assert_eq!(eob_write_off(closed_follow, "DEMO-CRN"), crown_write_off);
    assert_eq!(eob_write_off(closed_follow, "DEMO-BLD"), buildup_write_off);
    assert_eq!(primary["held_write_off_cents"], 0);
    assert_eq!(closed_follow["held_write_off_cents"], 0);
    assert_eq!(desk.ledger(&patient_id).await["write_off_pending_cents"], 0);
}

async fn add_aetna_secondary(desk: &Desk, patient_id: &str) {
    let aetna_plan: String = desk
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT plan.id FROM insurance_plan plan \
                     JOIN carrier ON carrier.id = plan.carrier_id \
                     WHERE carrier.name = 'Aetna' AND plan.name = 'PPO'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{AETNA_COVERAGE}', chart_id, '{aetna_plan}', subscriber_person_id, \
                'self', 'secondary', '2000-01-01', 'AETNA-MEMBER' \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
}

#[tokio::test]
async fn the_primary_names_aetna_before_its_first_eob() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    add_aetna_secondary(&desk, &patient_id).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(card["claim_id"], claim_id);
    assert_eq!(card["carrier"], "Delta");
    assert_eq!(card["next_carrier"], "Aetna");
    let lines = card["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert!(
        lines
            .iter()
            .any(|line| line["code"] == "DEMO-CRN" && line["eob"].is_null())
    );
    assert!(
        lines
            .iter()
            .any(|line| line["code"] == "DEMO-BLD" && line["eob"].is_null())
    );
}

fn secondary_payment_line(line: &Value) -> Value {
    let (write_off, paid, patient) = match line["code"].as_str().unwrap() {
        "DEMO-CRN" => (27_000, 29_500, 29_500),
        "DEMO-BLD" => (6_500, 7_125, 7_125),
        other => panic!("unexpected code {other}"),
    };
    json!({
        "procedure_id": line["procedure_id"],
        "allowed_cents": line["allowed_cents"],
        "write_off_cents": write_off,
        "paid_cents": paid,
        "patient_cents": patient,
        "reason_codes": [],
    })
}

#[tokio::test]
async fn the_ledger_names_delta_then_aetna_on_the_insurance_payments() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    add_aetna_secondary(&desk, &patient_id).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "primary-eob"))
            .await
            .status,
        StatusCode::OK
    );
    let follow_id = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["follows_claim_id"] == claim_id)
        .unwrap()["claim_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        desk.submit(&follow_id, "submit-follow").await.status,
        StatusCode::OK
    );
    let follow = desk.claims(&patient_id).await["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["claim_id"] == follow_id)
        .unwrap()
        .clone();
    let lines: Vec<Value> = follow["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(secondary_payment_line)
        .collect();
    assert_eq!(
        desk.eob(
            &follow_id,
            json!({
                "idempotency_key": "follow-eob",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": lines,
            }),
        )
        .await
        .status,
        StatusCode::OK
    );
    let rows = desk.ledger(&patient_id).await["rows"]
        .as_array()
        .unwrap()
        .clone();
    let charge = rows.iter().find(|row| row["kind"] == "charge").unwrap();
    assert_eq!(charge["payer"], Value::Null);
    let payments: Vec<(String, String, i64)> = rows
        .iter()
        .filter(|row| row["kind"] == "insurance_payment")
        .map(|row| {
            (
                row["payer"].as_str().unwrap().to_string(),
                row["code"].as_str().unwrap().to_string(),
                row["amount_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        payments,
        vec![
            ("Delta".to_string(), "DEMO-CRN".to_string(), 59_000),
            ("Delta".to_string(), "DEMO-BLD".to_string(), 14_250),
            ("Aetna".to_string(), "DEMO-CRN".to_string(), 29_500),
            ("Aetna".to_string(), "DEMO-BLD".to_string(), 7_125),
        ]
    );
}

fn patient_share_eob(card: &Value, key: &str) -> Value {
    let lines: Vec<Value> = card["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let fee = line["fee_cents"].as_i64().unwrap();
            let allowed = line["allowed_cents"].as_i64().unwrap();
            json!({
                "procedure_id": line["procedure_id"],
                "allowed_cents": allowed,
                "write_off_cents": fee - allowed,
                "paid_cents": 0,
                "patient_cents": allowed,
                "reason_codes": [],
            })
        })
        .collect();
    json!({
        "idempotency_key": key,
        "office_id": DEMO_OFFICE_ID,
        "method": "check",
        "lines": lines,
    })
}

async fn standing_entries(desk: &Desk, procedure_id: &str) -> Vec<String> {
    let procedure_id = procedure_id.to_string();
    desk.store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT DISTINCT entry.id FROM journal_entry entry \
                     JOIN journal_line line ON line.entry_id = entry.id \
                     WHERE line.procedure_id = ?1 AND entry.state = 'standing' \
                     ORDER BY entry.id DESC",
                )
                .unwrap();
            statement
                .query_map([procedure_id], |row| row.get(0))
                .unwrap()
                .collect::<Result<Vec<String>, _>>()
                .unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_chart_correction_that_changes_the_code_on_a_follow_claim_answers_follow_claim_line_changed()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    desk.execute(format!(
        "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, \
                               subscriber_relationship, ordinal, effective_from, member_id) \
         SELECT '{SECONDARY_COVERAGE}', chart_id, insurance_plan_id, subscriber_person_id, \
                'self', 'secondary', '2000-01-01', member_id \
         FROM coverage WHERE ordinal = 'primary' AND chart_id = \
              (SELECT id FROM chart WHERE patient_id = '{patient_id}' AND role = 'office')"
    ))
    .await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let posted = desk.eob(&claim_id, patient_share_eob(&card, "eob")).await;
    assert_eq!(posted.status, StatusCode::OK, "{}", posted.json());
    let cards = desk.claims(&patient_id).await;
    let follow = cards["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["follows_claim_id"] == claim_id)
        .unwrap();
    assert_eq!(follow["status"], "created");
    assert_eq!(follow["follows_claim_id"], claim_id);
    let procedure_id = follow["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["code"] == "DEMO-CRN")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    let entries = standing_entries(&desk, &procedure_id).await;
    assert_eq!(entries.len(), 1);
    let reversed = desk
        .post(
            &format!("/api/journal-entries/{}/reverse", entries[0]),
            json!({ "idempotency_key": "reverse-charge" }),
        )
        .await;
    assert_eq!(reversed.status, StatusCode::OK, "{}", reversed.json());
    let chart_id = desk.chart_of(&patient_id).await;
    let dentist = desk.as_user(DENTIST).await;
    let refused = dentist
        .revise_code(&chart_id, &procedure_id, "revise-code", "DEMO-BLD")
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.json());
    assert_eq!(refused.error(), "follow_claim_line_changed");
    assert_eq!(
        refused.message(),
        "That procedure is on a claim to the next payer, so its fee and code cannot change. Close that claim first."
    );
}

async fn document_id(desk: &Desk, relative: &str) -> String {
    let relative = relative.to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT id FROM document WHERE relative_path = ?1",
                    [relative],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

struct FiledDocument<'a> {
    key: &'a str,
    file_name: &'a str,
    kind: &'a str,
    teeth: &'a [&'a str],
    procedure_id: Option<&'a str>,
    acquired_on: Option<&'a str>,
}

async fn register_file(
    desk: &Desk,
    files: &SharedFiles,
    chart_id: &str,
    file: FiledDocument<'_>,
) -> String {
    let relative = files.put(chart_id, file.file_name);
    let mut command = json!({
        "command": "register_document",
        "relative_path": relative,
        "kind": file.kind,
        "teeth": file.teeth,
    });
    if let Some(procedure_id) = file.procedure_id {
        command["procedure_id"] = json!(procedure_id);
    }
    if let Some(acquired_on) = file.acquired_on {
        command["acquired_on"] = json!(acquired_on);
    }
    let dentist = desk.as_user(DENTIST).await;
    let reply = dentist
        .post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({ "idempotency_key": file.key, "commands": [command] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    document_id(desk, &relative).await
}

fn attachment_fields(
    document_id: &str,
    kind: &str,
    teeth: &[&str],
    acquired_on: Option<&str>,
) -> Value {
    json!({
        "document_id": document_id,
        "kind": kind,
        "teeth": teeth,
        "acquired_on": acquired_on,
        "sent": false,
        "sent_at": null,
    })
}

#[tokio::test]
async fn a_claim_created_with_document_ids_carries_them_as_attachments_and_one_on_another_chart_is_refused()
 {
    let (desk, files) = sharing_desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let chart_id = desk.chart_of(&patient_id).await;
    let view = desk.claims(&patient_id).await;
    let crown_id = view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|procedure| procedure["code"] == "DEMO-CRN")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    let buildup_id = view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|procedure| procedure["code"] == "DEMO-BLD")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    let radiograph = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "crown-film",
            file_name: "crown.png",
            kind: "radiograph",
            teeth: &["14"],
            procedure_id: Some(&crown_id),
            acquired_on: Some("2026-11-03"),
        },
    )
    .await;
    let mistaken = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "mistaken-film",
            file_name: "mistaken.png",
            kind: "scan",
            teeth: &["8"],
            procedure_id: None,
            acquired_on: None,
        },
    )
    .await;
    desk.execute(format!(
        "UPDATE document SET status = 'entered_in_error' WHERE id = '{mistaken}'"
    ))
    .await;
    let form = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "form-file",
            file_name: "form.png",
            kind: "form",
            teeth: &["19"],
            procedure_id: None,
            acquired_on: None,
        },
    )
    .await;
    let photo = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "photo-file",
            file_name: "photo.png",
            kind: "photo",
            teeth: &["3"],
            procedure_id: None,
            acquired_on: None,
        },
    )
    .await;
    let other_patient = desk.patient(OTHER_CHART_NUMBER).await;
    let other_chart = desk.chart_of(&other_patient).await;
    let other = register_file(
        &desk,
        &files,
        &other_chart,
        FiledDocument {
            key: "other-film",
            file_name: "other.png",
            kind: "radiograph",
            teeth: &["30"],
            procedure_id: None,
            acquired_on: Some("2026-01-02"),
        },
    )
    .await;
    let listed = desk
        .get(&format!(
            "/api/patients/{patient_id}/claims/attachable-documents"
        ))
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.json());
    let listed_ids: Vec<String> = listed
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["document_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        listed_ids,
        vec![photo.clone(), form.clone(), radiograph.clone()]
    );
    let created = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": "create",
                "coverage_id": view["coverages"][0]["coverage_id"],
                "procedure_ids": [crown_id],
                "document_ids": [radiograph, photo],
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.json());
    let claim_id = created.json()["claim_id"].as_str().unwrap().to_string();
    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(
        card["attachments"],
        json!([
            attachment_fields(&radiograph, "radiograph", &["14"], Some("2026-11-03")),
            attachment_fields(&photo, "photo", &["3"], None),
        ])
    );
    let claims_before = desk.count("SELECT COUNT(*) FROM claim").await;
    let events_before = desk
        .count("SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'")
        .await;
    let commands_before = desk.count("SELECT COUNT(*) FROM command").await;
    let failed =
        "SELECT COUNT(*) FROM audit_event WHERE action = 'create_claim' AND outcome = 'failed'";
    let failed_before = desk.count(failed).await;
    let coverage_id = view["coverages"][0]["coverage_id"].clone();
    let refuse = |key: &str, document_id: &str| {
        json!({
            "idempotency_key": key,
            "coverage_id": coverage_id,
            "procedure_ids": [buildup_id],
            "document_ids": [document_id],
        })
    };
    let other_chart_refusal = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            refuse("other-chart", &other),
        )
        .await;
    assert_eq!(other_chart_refusal.status, StatusCode::CONFLICT);
    assert_eq!(other_chart_refusal.error(), "document_on_another_chart");
    assert_eq!(
        other_chart_refusal.message(),
        "That document is on another chart."
    );
    let unknown = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            refuse("unknown-document", MISSING),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::CONFLICT);
    assert_eq!(unknown.error(), "unknown_document");
    assert_eq!(unknown.message(), "That document is not known.");
    let entered = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            refuse("entered-in-error", &mistaken),
        )
        .await;
    assert_eq!(entered.status, StatusCode::CONFLICT);
    assert_eq!(entered.error(), "document_not_registered");
    assert_eq!(
        entered.message(),
        "That document was entered in error and cannot be attached."
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM claim").await,
        claims_before
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM chart_event WHERE stream_type = 'claim'")
            .await,
        events_before
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM command").await,
        commands_before
    );
    assert_eq!(desk.count(failed).await, failed_before + 3);
    assert_eq!(
        desk.card_of(&patient_id, &claim_id).await["attachments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn the_attachable_documents_read_is_forbidden_without_claim_prepare_and_never_returns_a_path()
{
    let (desk, files) = sharing_desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let chart_id = desk.chart_of(&patient_id).await;
    let view = desk.claims(&patient_id).await;
    let crown_id = view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|procedure| procedure["code"] == "DEMO-CRN")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    let radiograph = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "crown-film",
            file_name: "crown.png",
            kind: "radiograph",
            teeth: &["14"],
            procedure_id: Some(&crown_id),
            acquired_on: Some("2026-11-03"),
        },
    )
    .await;
    let path = format!("/api/patients/{patient_id}/claims/attachable-documents");
    let listed = desk.get(&path).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.json());
    let rows = listed.json();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["document_id"] == radiograph)
        .unwrap()
        .clone();
    let mut keys: Vec<&str> = row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "acquired_on",
            "document_id",
            "kind",
            "procedure_code",
            "teeth"
        ]
    );
    assert_eq!(
        row,
        json!({
            "document_id": radiograph,
            "kind": "radiograph",
            "teeth": ["14"],
            "procedure_code": "DEMO-CRN",
            "acquired_on": "2026-11-03",
        })
    );
    assert!(
        !listed
            .body
            .windows(13)
            .any(|bytes| bytes == b"relative_path")
    );
    assert!(!listed.body.windows(8).any(|bytes| bytes == b"checksum"));
    assert!(!listed.body.windows(9).any(|bytes| bytes == b"crown.png"));
    let documents_before = desk.count("SELECT COUNT(*) FROM document").await;
    let claims_before = desk.count("SELECT COUNT(*) FROM claim").await;
    let view_only = desk.as_user(VIEW_ONLY).await;
    let denied = view_only.get(&path).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.error(), "forbidden");
    assert_eq!(
        denied_count(&desk, "attachable_documents", "claim.prepare").await,
        1
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM document").await,
        documents_before
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM claim").await,
        claims_before
    );
}

#[tokio::test]
async fn posting_a_recoupment_updates_claims_ledger_day_sheet_and_enforces_auth_and_refusals() {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    assert_eq!(
        desk.eob(&claim_id, eob_body(&card, "eob")).await.status,
        StatusCode::OK
    );

    let paid_card = desk.claim_card(&patient_id).await;
    let line_by_code = |card: &Value, code: &str| {
        card["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == code)
            .unwrap()
            .clone()
    };
    let crown_id = line_by_code(&paid_card, "DEMO-CRN")["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        line_by_code(&paid_card, "DEMO-CRN")["recoupable_cents"],
        59_000
    );
    assert_eq!(
        line_by_code(&paid_card, "DEMO-BLD")["recoupable_cents"],
        14_250
    );

    let path = format!("/api/claims/{claim_id}/recoupments");

    let unauth = send(
        &desk.app,
        request(
            Method::POST,
            &path,
            None,
            Some(json!({
                "idempotency_key": "unauth",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "check",
                "reason": "Duplicate payment",
            })),
        ),
    )
    .await
    .0;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    let no_perm = desk.as_user(ADJUDICATE_ONLY).await;
    let forbidden = no_perm
        .post(
            &path,
            json!({
                "idempotency_key": "no-perm",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "check",
                "reason": "Duplicate payment",
            }),
        )
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    let bad_method = desk
        .post(
            &path,
            json!({
                "idempotency_key": "bad-method",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "cash",
                "reason": "Bad method",
            }),
        )
        .await;
    assert_eq!(bad_method.status, StatusCode::BAD_REQUEST);

    let unknown_claim = desk
        .post(
            &format!("/api/claims/{MISSING}/recoupments"),
            json!({
                "idempotency_key": "missing-claim",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "check",
                "reason": "Unknown",
            }),
        )
        .await;
    assert_eq!(unknown_claim.status, StatusCode::NOT_FOUND);

    let foreign_proc = desk
        .post(
            &path,
            json!({
                "idempotency_key": "foreign-proc",
                "procedure_id": MISSING,
                "amount_cents": 12_000,
                "method": "check",
                "reason": "Not on claim",
            }),
        )
        .await;
    assert_eq!(foreign_proc.status, StatusCode::CONFLICT);
    assert_eq!(foreign_proc.error(), "procedure_not_on_claim");
    assert_eq!(
        foreign_proc.message(),
        "That procedure is not on this claim."
    );

    let blank_reason = desk
        .post(
            &path,
            json!({
                "idempotency_key": "blank-reason",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "check",
                "reason": "   ",
            }),
        )
        .await;
    assert_eq!(blank_reason.status, StatusCode::CONFLICT);
    assert_eq!(blank_reason.error(), "reason_required");

    let blank_code = desk
        .post(
            &path,
            json!({
                "idempotency_key": "blank-code",
                "procedure_id": crown_id,
                "amount_cents": 12_000,
                "method": "check",
                "reason_code": " ",
                "reason": "Has reason",
            }),
        )
        .await;
    assert_eq!(blank_code.status, StatusCode::CONFLICT);
    assert_eq!(blank_code.error(), "recoupment_reason_code_empty");

    let too_much = desk
        .post(
            &path,
            json!({
                "idempotency_key": "too-much",
                "procedure_id": crown_id,
                "amount_cents": 59_001,
                "method": "check",
                "reason": "Over paid",
            }),
        )
        .await;
    assert_eq!(too_much.status, StatusCode::CONFLICT);
    assert_eq!(too_much.error(), "recoupment_exceeds_paid");
    assert_eq!(
        too_much.message(),
        "Only $590.00 paid on this claim line can be recouped, so $590.01 cannot be posted."
    );

    let manager = desk.as_user(prakari::demo::DEMO_MANAGER_USER_ID).await;
    let before_sheet = manager
        .get(&format!("/api/day-sheet?office_id={DEMO_OFFICE_ID}"))
        .await;
    assert_eq!(before_sheet.status, StatusCode::OK);
    let before_total = before_sheet.json()["refunds"]["total_cents"]
        .as_i64()
        .unwrap();
    let before_check = before_sheet.json()["refunds"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["tender"] == "check")
        .map(|line| line["cents"].as_i64().unwrap())
        .unwrap_or(0);

    let payer_poster = desk.as_user(POST_PAYMENT_ONLY).await;
    let body = json!({
        "idempotency_key": "recoup-w9-05",
        "procedure_id": crown_id,
        "amount_cents": 12_000,
        "method": "check",
        "reason_code": "CO-45",
        "reason": "Duplicate payment takeback",
    });
    let posted = payer_poster.post(&path, body.clone()).await;
    assert_eq!(posted.status, StatusCode::OK, "{}", posted.json());
    let posted_json = posted.json();
    assert!(posted_json["recoupment_id"].is_string());
    assert!(posted_json["entry_id"].is_string());

    let replay = payer_poster.post(&path, body).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), posted_json);

    let after_card = desk.claim_card(&patient_id).await;
    assert_eq!(after_card["status"], "closed");
    assert_eq!(
        line_by_code(&after_card, "DEMO-CRN")["recoupable_cents"],
        47_000
    );
    assert_eq!(
        line_by_code(&after_card, "DEMO-BLD")["recoupable_cents"],
        14_250
    );

    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], PATIENT_CENTS + 12_000);
    assert_eq!(ledger["patient_due_cents"], PATIENT_CENTS + 12_000);
    let recoup_row = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "insurance_recoupment")
        .unwrap();
    assert_eq!(recoup_row["payer"], "Delta");
    assert_eq!(recoup_row["tender"], "check");
    assert_eq!(recoup_row["amount_cents"], 12_000);
    assert_eq!(recoup_row["reason"], "Duplicate payment takeback");
    assert_eq!(recoup_row["entry_id"], posted_json["entry_id"]);
    assert_eq!(recoup_row["allowed_actions"], json!([]));

    let sheet = manager
        .get(&format!("/api/day-sheet?office_id={DEMO_OFFICE_ID}"))
        .await;
    assert_eq!(sheet.status, StatusCode::OK);
    let refunds = sheet.json()["refunds"].clone();
    assert_eq!(refunds["total_cents"], before_total + 12_000);
    let check_refund = refunds["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["tender"] == "check")
        .unwrap();
    assert_eq!(check_refund["cents"], before_check + 12_000);
}

fn remittance_text(claim_id: &str, unknown_id: &str) -> String {
    let segments = [
        "BPR*I*732.5*C*CHK************20261120".to_string(),
        "TRN*1*0004512788*1941234567".to_string(),
        "N1*PR*EXAMPLE DENTAL PLAN*XV*99999".to_string(),
        format!("CLP*{claim_id}*1*1800*732.5*732.5*12*EDP2026324000017*11*1"),
        "NM1*QC*1*LOVELACE*ADA****MI*XJ4400217".to_string(),
        "SVC*AD:DEMO-CRN*1450*590**1".to_string(),
        "CAS*CO*45*270".to_string(),
        "CAS*PR*2*590".to_string(),
        "AMT*B6*1180".to_string(),
        "SVC*AD:DEMO-BLD*350*142.5**1".to_string(),
        "CAS*CO*45*65".to_string(),
        "CAS*PR*2*142.5".to_string(),
        "AMT*B6*285".to_string(),
        format!("CLP*{unknown_id}*4*100*0***12*EDP2026324000018"),
        "NM1*QC*1*NAKAMURA*JOEL****MI*KT2200981".to_string(),
        "SVC*AD:DEMO-CRN*100*0".to_string(),
        "CAS*CO*45*100".to_string(),
    ];
    let mut lines = vec![
        "ISA*00*          *00*          *ZZ*EXDENTALPLAN   *ZZ*MAPLEDENTAL    *261120*0915*^*00501*000000101*0*P*:".to_string(),
        "GS*HP*EXDENTALPLAN*MAPLEDENTAL*20261120*0915*101*X*005010X221A1".to_string(),
        "ST*835*0001".to_string(),
    ];
    lines.extend(segments.iter().cloned());
    lines.push(format!("SE*{}*0001", segments.len() + 2));
    lines.push("GE*1*101".to_string());
    lines.push("IEA*1*000000101".to_string());
    lines.iter().map(|line| format!("{line}~\n")).collect()
}

#[tokio::test]
async fn importing_an_835_returns_the_exact_proposals_and_the_eob_route_posts_the_first_once_even_when_sent_twice()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let lines = card["lines"].as_array().unwrap();
    let before = money_rows(&desk).await;
    let reply = desk
        .post(
            "/api/remittances",
            json!({ "text": remittance_text(&claim_id, MISSING) }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let imported = reply.json();
    let remittance = &imported["remittances"][0];
    assert_eq!(
        (
            remittance["trace"].as_str(),
            remittance["payer_id"].as_str(),
            remittance["payer_name"].as_str(),
            remittance["method"].as_str(),
            remittance["total_cents"].as_i64(),
            remittance["paid_on"].as_str(),
            remittance["provider_adjustments"].clone(),
        ),
        (
            Some("0004512788"),
            Some("1941234567"),
            Some("EXAMPLE DENTAL PLAN"),
            Some("check"),
            Some(PAID_CENTS),
            Some("2026-11-20"),
            json!([]),
        )
    );
    let proposals = remittance["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 2);
    let patient_name = proposals[0]["patient_name"].as_str().unwrap().to_string();
    assert_eq!(
        proposals[0],
        json!({
            "control_number": claim_id,
            "idempotency_key": "835:1941234567:0004512788:1",
            "patient_id": patient_id,
            "patient_name": patient_name,
            "outcome": {
                "kind": "eob",
                "claim_id": claim_id,
                "carrier": "Delta",
                "office_id": DEMO_OFFICE_ID,
                "method": "check",
                "lines": [
                    {
                        "procedure_id": lines[0]["procedure_id"],
                        "code": "DEMO-CRN",
                        "allowed_cents": 118_000,
                        "write_off_cents": 27_000,
                        "paid_cents": 59_000,
                        "patient_cents": 59_000,
                        "open_cents": 0,
                        "reason_codes": ["CO-45", "PR-2"],
                    },
                    {
                        "procedure_id": lines[1]["procedure_id"],
                        "code": "DEMO-BLD",
                        "allowed_cents": 28_500,
                        "write_off_cents": 6_500,
                        "paid_cents": 14_250,
                        "patient_cents": 14_250,
                        "open_cents": 0,
                        "reason_codes": ["CO-45", "PR-2"],
                    },
                ],
            },
        })
    );
    assert_eq!(
        proposals[1],
        json!({
            "control_number": MISSING,
            "idempotency_key": "835:1941234567:0004512788:2",
            "patient_id": null,
            "patient_name": "JOEL NAKAMURA",
            "outcome": {
                "kind": "by_hand",
                "reason": format!("No claim matches {MISSING}. Post it by hand."),
            },
        })
    );
    assert_eq!(
        money_rows(&desk).await,
        vec![before[0], before[1], before[2], before[3] + 1]
    );
    let outcome = &proposals[0]["outcome"];
    let body = json!({
        "idempotency_key": proposals[0]["idempotency_key"],
        "office_id": outcome["office_id"],
        "method": outcome["method"],
        "lines": outcome["lines"].as_array().unwrap().iter().map(|line| json!({
            "procedure_id": line["procedure_id"],
            "allowed_cents": line["allowed_cents"],
            "write_off_cents": line["write_off_cents"],
            "paid_cents": line["paid_cents"],
            "patient_cents": line["patient_cents"],
            "open_cents": line["open_cents"],
            "reason_codes": line["reason_codes"],
        })).collect::<Vec<_>>(),
    });
    let receipts_before = desk.count("SELECT COUNT(*) FROM receipt").await;
    let posted = desk.eob(&claim_id, body.clone()).await;
    assert_eq!(posted.status, StatusCode::OK);
    assert_eq!(
        (
            posted.json()["write_off_cents"].as_i64(),
            posted.json()["paid_cents"].as_i64(),
            posted.json()["patient_cents"].as_i64()
        ),
        (Some(WRITE_OFF_CENTS), Some(PAID_CENTS), Some(PATIENT_CENTS))
    );
    let after_first = money_rows(&desk).await;
    let again = desk.eob(&claim_id, body).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.json(), posted.json());
    assert_eq!(money_rows(&desk).await, after_first);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM receipt").await,
        receipts_before + 1
    );
}

#[tokio::test]
async fn importing_a_remittance_needs_a_session_and_both_claim_permissions_and_stores_nothing_otherwise()
 {
    let desk = desk().await;
    let body = json!({ "text": "ISA" });
    let (signed_out, _) = send(
        &desk.app,
        request(Method::POST, "/api/remittances", None, Some(body.clone())),
    )
    .await;
    assert_eq!(signed_out.status, StatusCode::UNAUTHORIZED);
    let missing_first = [BARE_USER, PREPARE_ONLY, VIEW_ONLY, POST_PAYMENT_ONLY];
    for user in missing_first {
        let reply = desk
            .as_user(user)
            .await
            .post("/api/remittances", body.clone())
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{user}");
        assert_eq!(reply.json(), json!({ "error": "forbidden" }), "{user}");
    }
    let adjudicate_only = desk
        .as_user(ADJUDICATE_ONLY)
        .await
        .post("/api/remittances", body)
        .await;
    assert_eq!(adjudicate_only.status, StatusCode::FORBIDDEN);
    assert_eq!(adjudicate_only.json(), json!({ "error": "forbidden" }));
    assert_eq!(
        denied_count(&desk, "import_remittance", "claim.adjudicate").await,
        4
    );
    assert_eq!(
        denied_count(&desk, "import_remittance", "claim.post_payment").await,
        1
    );
    assert_eq!(desk.count("SELECT COUNT(*) FROM inbox_message").await, 0);
}

#[tokio::test]
async fn d4341_claim_shows_quadrant_and_attachment_problems_attaches_perio_chart_over_http_and_submits()
 {
    let (desk, files) = sharing_desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let chart_id = desk.chart_of(&patient_id).await;
    let srp_code_id: String = desk
        .store
        .call(|db| {
            db.conn().query_row(
                "SELECT id FROM procedurecode WHERE code = 'D4341'",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap()
        .unwrap();
    let office_id: String = desk
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
                    row.get(0)
                })
        })
        .await
        .unwrap()
        .unwrap();
    let provider_id: String = desk
        .store
        .call(|db| {
            db.conn().query_row(
                "SELECT id FROM provider WHERE npi IS NOT NULL ORDER BY id LIMIT 1",
                [],
                |row| row.get(0),
            )
        })
        .await
        .unwrap()
        .unwrap();
    let clinician = desk.as_user(DENTIST).await;
    let service_date = desk
        .store
        .call(|db| {
            local_time::local_today(db, DEMO_OFFICE_ID)
                .unwrap()
                .to_string()
        })
        .await
        .unwrap();
    let targets = [
        json!({ "numbering_system": "universal", "tooth": null, "surfaces": null, "region_kind": "quadrant", "region": "upper_right" }),
        json!({ "numbering_system": "universal", "tooth": null, "surfaces": null, "region_kind": "quadrant", "region": "upper_left" }),
        json!({ "numbering_system": "universal", "tooth": null, "surfaces": null, "region_kind": "quadrant", "region": "lower_left" }),
        json!({ "numbering_system": null, "tooth": null, "surfaces": null, "region_kind": "whole_mouth", "region": null }),
    ];
    let commands: Vec<Value> = targets
        .into_iter()
        .map(|target| {
            json!({
                "command": "complete_procedure",
                "input": {
                    "chart_id": chart_id,
                    "procedure_code_id": srp_code_id,
                    "service_date": service_date,
                    "provider_id": provider_id,
                    "office_id": office_id,
                    "target": target,
                    "plan_item_id": null,
                    "material": null,
                    "alloy": null,
                }
            })
        })
        .collect();
    let completed = clinician
        .post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({ "idempotency_key": "srp-4q", "commands": commands }),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{}", completed.json());

    let view = desk.claims(&patient_id).await;
    let coverage_id = view["coverages"][0]["coverage_id"]
        .as_str()
        .unwrap()
        .to_string();
    let srp_ids: Vec<String> = view["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .filter(|procedure| procedure["code"] == "D4341")
        .map(|procedure| procedure["procedure_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(srp_ids.len(), 4);

    let created = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": "create-srp-claim",
                "coverage_id": coverage_id,
                "procedure_ids": srp_ids,
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.json());
    let claim_id = created.json()["claim_id"].as_str().unwrap().to_string();

    let card = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(
        card["allowed_actions"],
        json!(["submit", "attach", "discard"])
    );
    assert_eq!(
        card["problems"],
        json!([
            {
                "code": "quadrant_missing",
                "severity": "error",
                "line_number": 4,
                "procedure_id": srp_ids[3],
                "field": "quadrant",
                "message": "D4341 needs a quadrant.",
                "suggested_codes": [],
            },
            {
                "code": "attachment_missing",
                "severity": "error",
                "line_number": null,
                "procedure_id": null,
                "field": "attachment",
                "message": "D4341 needs a periodontal chart or narrative attachment for Delta.",
                "suggested_codes": [],
            }
        ])
    );

    let blocked = desk.submit(&claim_id, "submit-blocked").await;
    assert_eq!(blocked.status, StatusCode::CONFLICT);
    assert_eq!(blocked.error(), "claim_scrub_failed");
    assert_eq!(
        blocked.message(),
        "This claim cannot be submitted yet. D4341 needs a quadrant. D4341 needs a periodontal chart or narrative attachment for Delta."
    );

    let fixed = clinician
        .post(
            &format!("/api/charts/{chart_id}/commands"),
            json!({
                "idempotency_key": "fix-srp-quad",
                "commands": [{
                    "command": "revise_procedure",
                    "procedure_id": srp_ids[3],
                    "target": {
                        "numbering_system": "universal",
                        "tooth": null,
                        "surfaces": null,
                        "region_kind": "quadrant",
                        "region": "lower_right",
                    },
                    "reason": "Charted missing quadrant",
                }],
            }),
        )
        .await;
    assert_eq!(fixed.status, StatusCode::OK, "{}", fixed.json());
    let after_fix = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(after_fix["lines"][3]["region"], "lower_right");
    assert_eq!(after_fix["problems"].as_array().unwrap().len(), 1);
    assert_eq!(after_fix["problems"][0]["code"], "attachment_missing");

    let perio_id = register_file(
        &desk,
        &files,
        &chart_id,
        FiledDocument {
            key: "srp-perio-chart",
            file_name: "perio.png",
            kind: "perio_chart",
            teeth: &[],
            procedure_id: None,
            acquired_on: Some(&service_date),
        },
    )
    .await;

    let bad_empty = desk
        .post(
            &format!("/api/claims/{claim_id}/attachments"),
            json!({ "idempotency_key": "empty-docs", "document_ids": [] }),
        )
        .await;
    assert_eq!(bad_empty.status, StatusCode::BAD_REQUEST);

    let bad_extra = desk
        .post(
            &format!("/api/claims/{claim_id}/attachments"),
            json!({ "idempotency_key": "extra-field", "document_ids": [perio_id], "stray": true }),
        )
        .await;
    assert_eq!(bad_extra.status, StatusCode::BAD_REQUEST);

    let attached = desk
        .post(
            &format!("/api/claims/{claim_id}/attachments"),
            json!({ "idempotency_key": "attach-perio", "document_ids": [perio_id] }),
        )
        .await;
    assert_eq!(attached.status, StatusCode::OK, "{}", attached.json());
    let replayed = desk
        .post(
            &format!("/api/claims/{claim_id}/attachments"),
            json!({ "idempotency_key": "attach-perio", "document_ids": [perio_id] }),
        )
        .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), attached.json());

    let ready = desk.card_of(&patient_id, &claim_id).await;
    assert_eq!(ready["problems"], json!([]));
    assert_eq!(
        ready["attachments"],
        json!([attachment_fields(
            &perio_id,
            "perio_chart",
            &[],
            Some(&service_date)
        )])
    );

    let submitted = desk.submit(&claim_id, "submit-after-attach").await;
    assert_eq!(submitted.status, StatusCode::OK, "{}", submitted.json());

    let after_submit = desk
        .post(
            &format!("/api/claims/{claim_id}/attachments"),
            json!({ "idempotency_key": "attach-too-late", "document_ids": [perio_id] }),
        )
        .await;
    assert_eq!(after_submit.status, StatusCode::CONFLICT);
    assert_eq!(after_submit.error(), "claim_already_submitted");
}

#[tokio::test]
async fn w6_05_in_network_balance_billing_returns_409_payload_blocks_billing_override_with_403_and_allows_manager_override_with_reason()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let claim_id = desk.submitted_claim(&patient_id).await;
    let card = desk.claim_card(&patient_id).await;
    let full_fee_eob = |key: &str, override_reason: Option<&str>| -> Value {
        let lines: Vec<Value> = card["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| {
                json!({
                    "procedure_id": line["procedure_id"],
                    "allowed_cents": line["allowed_cents"],
                    "write_off_cents": 0,
                    "paid_cents": 0,
                    "patient_cents": line["fee_cents"],
                    "reason_codes": [],
                })
            })
            .collect();
        let mut body = json!({
            "idempotency_key": key,
            "office_id": DEMO_OFFICE_ID,
            "method": "check",
            "lines": lines,
        });
        if let Some(reason) = override_reason {
            body["balance_billing_override"] = json!(reason);
        }
        body
    };

    let before = money_rows(&desk).await;
    let blocked = desk.eob(&claim_id, full_fee_eob("bil-blocked", None)).await;
    assert_eq!(blocked.status, StatusCode::CONFLICT);
    assert_eq!(
        blocked.json(),
        json!({
            "error": "balance_billing_blocked",
            "message": "Patient cannot be billed above the contracted allowed amount of $1180.00 for DEMO-CRN. A manager override with a reason is required.",
            "code": "DEMO-CRN",
            "contracted_allowed_cents": 118_000,
            "attempted_cents": 145_000,
            "overridable": false,
        })
    );
    assert_eq!(money_rows(&desk).await, before);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");

    let denied_before = denied_count(&desk, "post_eob", "money.reverse_any").await;
    let mut forbidden_replies = Vec::new();
    for (index, id) in [claim_id.as_str(), MISSING, MALFORMED].iter().enumerate() {
        forbidden_replies.push(
            desk.eob(
                id,
                full_fee_eob(
                    &format!("bil-override-{index}"),
                    Some("Non-covered service"),
                ),
            )
            .await,
        );
    }
    for reply in &forbidden_replies {
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.body, forbidden_replies[0].body);
        assert_eq!(reply.json(), json!({ "error": "forbidden" }));
    }
    assert_eq!(
        denied_count(&desk, "post_eob", "money.reverse_any").await,
        denied_before + 3
    );

    let manager = desk.as_user(prakari::demo::DEMO_MANAGER_USER_ID).await;
    let manager_blocked = manager
        .eob(&claim_id, full_fee_eob("om-blocked", None))
        .await;
    assert_eq!(manager_blocked.status, StatusCode::CONFLICT);
    assert_eq!(
        manager_blocked.json(),
        json!({
            "error": "balance_billing_blocked",
            "message": "Patient cannot be billed above the contracted allowed amount of $1180.00 for DEMO-CRN. A manager override with a reason is required.",
            "code": "DEMO-CRN",
            "contracted_allowed_cents": 118_000,
            "attempted_cents": 145_000,
            "overridable": true,
        })
    );

    let blank = manager
        .eob(&claim_id, full_fee_eob("om-blank", Some("   ")))
        .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(
        blank.json(),
        json!({
            "error": "balance_billing_override_reason_required",
            "message": "A reason is required to bill above the contracted amount.",
        })
    );
    assert_eq!(desk.claim_card(&patient_id).await["status"], "submitted");

    let override_body = full_fee_eob(
        "om-override",
        Some("Non-covered upgrade authorized by patient"),
    );
    let posted = manager.eob(&claim_id, override_body.clone()).await;
    assert_eq!(posted.status, StatusCode::OK, "{}", posted.json());
    assert_eq!(posted.json()["write_off_cents"], 0);
    assert_eq!(posted.json()["paid_cents"], 0);
    assert_eq!(posted.json()["patient_cents"], 180_000);
    assert_eq!(desk.claim_card(&patient_id).await["status"], "closed");
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'override_balance_billing' AND outcome = 'success'"
        )
        .await,
        1
    );

    let after_override = money_rows(&desk).await;
    let replayed = manager.eob(&claim_id, override_body).await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), posted.json());
    assert_eq!(money_rows(&desk).await, after_override);

    let conflicted = manager
        .eob(
            &claim_id,
            full_fee_eob("om-override", Some("Different reason")),
        )
        .await;
    assert_eq!(conflicted.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn creating_a_claim_links_approved_predetermination_and_surfaces_code_tooth_and_fee_mismatch_warnings()
 {
    let desk = desk().await;
    let patient_id = desk.patient(CLAIMS_CHART_NUMBER).await;
    let view = desk.claims(&patient_id).await;
    let coverage_id = view["coverages"][0]["coverage_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (chart_id, crown_code_id, alt_code_id, provider_id, today) = desk
        .store
        .call({
            let patient_id = patient_id.clone();
            move |db| {
                let chart_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let crown_code_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE code = 'DEMO-CRN'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let alt_code_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE code = 'DEMO-BLD'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let provider_id: String = db
                    .conn()
                    .query_row(
                        "SELECT provider_id FROM provider_office WHERE office_id = ?1 \
                         ORDER BY provider_id LIMIT 1",
                        [DEMO_OFFICE_ID],
                        |row| row.get(0),
                    )
                    .unwrap();
                let today = local_time::local_today(db, DEMO_OFFICE_ID)
                    .unwrap()
                    .to_string();
                (chart_id, crown_code_id, alt_code_id, provider_id, today)
            }
        })
        .await
        .unwrap();

    let dentist = desk.as_user(DENTIST).await;
    let planned = dentist
        .chart_command(
            &chart_id,
            "plan-two-crowns",
            json!({
                "command": "plan_items",
                "items": [
                    {
                        "procedure_code_id": crown_code_id,
                        "phase": 1,
                        "target": {
                            "numbering_system": "universal",
                            "tooth": "12",
                            "surfaces": null,
                            "region_kind": null,
                            "region": null,
                        },
                        "material": null,
                        "alloy": null,
                    },
                    {
                        "procedure_code_id": crown_code_id,
                        "phase": 1,
                        "target": {
                            "numbering_system": "universal",
                            "tooth": "14",
                            "surfaces": null,
                            "region_kind": null,
                            "region": null,
                        },
                        "material": null,
                        "alloy": null,
                    }
                ]
            }),
        )
        .await;
    assert_eq!(planned.status, StatusCode::OK, "{}", planned.json());

    let summary = dentist
        .get(&format!("/api/charts/{chart_id}/summary"))
        .await
        .json();
    let plan_items = summary["plan"]["items"].as_array().unwrap();
    let item_match = plan_items
        .iter()
        .find(|item| item["target"] == "12")
        .unwrap()["plan_item_id"]
        .as_str()
        .unwrap()
        .to_string();
    let item_mismatch = plan_items
        .iter()
        .find(|item| item["target"] == "14")
        .unwrap()["plan_item_id"]
        .as_str()
        .unwrap()
        .to_string();

    let predet_match = dentist
        .post(
            &format!("/api/patients/{patient_id}/predeterminations"),
            json!({
                "idempotency_key": "pd-match",
                "coverage_id": coverage_id,
                "plan_item_ids": [item_match],
                "number": "PD-MATCH-1",
                "approved_cents": 59000,
                "expires_on": "2028-01-01",
            }),
        )
        .await;
    assert_eq!(
        predet_match.status,
        StatusCode::OK,
        "{}",
        predet_match.json()
    );
    let predet_match_id = predet_match.json()["predetermination_id"]
        .as_str()
        .unwrap()
        .to_string();

    let predet_mis = dentist
        .post(
            &format!("/api/patients/{patient_id}/predeterminations"),
            json!({
                "idempotency_key": "pd-mismatch",
                "coverage_id": coverage_id,
                "plan_item_ids": [item_mismatch],
                "number": "PD-MIS-2",
                "approved_cents": 59000,
                "expires_on": "2028-01-01",
            }),
        )
        .await;
    assert_eq!(predet_mis.status, StatusCode::OK, "{}", predet_mis.json());
    let predet_mis_id = predet_mis.json()["predetermination_id"]
        .as_str()
        .unwrap()
        .to_string();

    let complete_for = |code_id: &str, tooth: &str, plan_item_id: &str| {
        json!({
            "command": "complete_procedure",
            "input": {
                "chart_id": chart_id,
                "procedure_code_id": code_id,
                "service_date": today,
                "provider_id": provider_id,
                "office_id": DEMO_OFFICE_ID,
                "target": {
                    "numbering_system": "universal",
                    "tooth": tooth,
                    "surfaces": null,
                    "region_kind": null,
                    "region": null,
                },
                "plan_item_id": plan_item_id,
                "material": null,
                "alloy": null,
            }
        })
    };

    let c1 = dentist
        .chart_command(
            &chart_id,
            "comp-match-api",
            complete_for(&crown_code_id, "12", &item_match),
        )
        .await;
    assert_eq!(c1.status, StatusCode::OK, "{}", c1.json());
    let c1_cmd = c1.json()["command_id"].as_str().unwrap().to_string();
    let proc_match: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT stream_id FROM chart_event WHERE command_id = ?1 AND stream_type = 'procedure'",
                    [c1_cmd],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let clean_claim = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": "claim-clean-predet",
                "coverage_id": coverage_id,
                "procedure_ids": [proc_match],
            }),
        )
        .await;
    assert_eq!(clean_claim.status, StatusCode::OK, "{}", clean_claim.json());
    assert_eq!(clean_claim.json()["predetermination_id"], predet_match_id);
    assert_eq!(clean_claim.json()["predetermination_number"], "PD-MATCH-1");
    assert!(
        clean_claim
            .json()
            .get("predetermination_warnings")
            .is_none()
    );

    let c2 = dentist
        .chart_command(
            &chart_id,
            "comp-mis-api",
            complete_for(&alt_code_id, "15", &item_mismatch),
        )
        .await;
    assert_eq!(c2.status, StatusCode::OK, "{}", c2.json());
    let c2_cmd = c2.json()["command_id"].as_str().unwrap().to_string();
    let proc_mis: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT stream_id FROM chart_event WHERE command_id = ?1 AND stream_type = 'procedure'",
                    [c2_cmd],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let mis_claim = desk
        .post(
            &format!("/api/patients/{patient_id}/claims"),
            json!({
                "idempotency_key": "claim-mis-predet",
                "coverage_id": coverage_id,
                "procedure_ids": [proc_mis],
            }),
        )
        .await;
    assert_eq!(mis_claim.status, StatusCode::OK, "{}", mis_claim.json());
    let mis_body = mis_claim.json();
    assert_eq!(mis_body["predetermination_id"], predet_mis_id);
    assert_eq!(mis_body["predetermination_number"], "PD-MIS-2");
    let warnings = mis_body["predetermination_warnings"].as_array().unwrap();
    let fields: Vec<&str> = warnings
        .iter()
        .map(|w| w["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, vec!["code", "tooth", "fee"]);

    let cards = desk.claims(&patient_id).await;
    let listed_mis = cards["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["claim_id"] == mis_body["claim_id"])
        .unwrap();
    assert_eq!(listed_mis["predetermination_id"], predet_mis_id);
    assert_eq!(listed_mis["predetermination_number"], "PD-MIS-2");
    assert_eq!(
        listed_mis["predetermination_warnings"],
        mis_body["predetermination_warnings"]
    );
}
