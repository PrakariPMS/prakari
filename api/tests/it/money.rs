use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_BILLING_USER_ID, DEMO_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const OFFICE_MANAGER: &str = "01JD0000000000000000009991";
const BARE_USER: &str = "01JD0000000000000000009992";
const MISSING: &str = "01JD00000000000000000099ZZ";
const MONEY_CHART_NUMBER: &str = "C-1022";
const UNCHARGED_CHART_NUMBER: &str = "C-1025";
const SEEDED_CREDIT: i64 = 73_250;
const SEEDED_RECEIPTS: i64 = 5;
const SEEDED_DEPOSITS: i64 = 3;
const SEEDED_REFUNDS: i64 = 1;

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

async fn desk_as(user_id: &str) -> Desk {
    let store = startup::every_day_demo_store().unwrap();
    store
        .call(|db| {
            for (user, name, template) in [
                (OFFICE_MANAGER, "Office Manager", Some("om")),
                (BARE_USER, "Bare", None),
            ] {
                db.conn()
                    .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", [user, name])
                    .unwrap();
                if let Some(template) = template {
                    db.conn()
                        .execute(
                            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                             SELECT ?1, ?2, id, '2000-01-01' FROM role WHERE template_key = ?3",
                            [user, user, template],
                        )
                        .unwrap();
                }
            }
        })
        .await
        .unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, user_id).await;
    Desk { app, store, cookie }
}

async fn desk() -> Desk {
    desk_as(DEMO_USER_ID).await
}

impl Desk {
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

    async fn ledger(&self, patient_id: &str) -> Value {
        let reply = self
            .get(&format!("/api/patients/{patient_id}/ledger"))
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }

    async fn procedure_of(&self, patient_id: &str) -> String {
        let patient_id = patient_id.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT procedure.id FROM procedure \
                         JOIN chart ON chart.id = procedure.chart_id \
                         WHERE chart.patient_id = ?1 ORDER BY procedure.id LIMIT 1",
                        [patient_id],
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

    async fn execute(&self, sql: &'static str) {
        self.store
            .call(move |db| {
                db.conn().execute(sql, []).unwrap();
            })
            .await
            .unwrap();
    }

    async fn charge_all(&self, patient_id: &str, key: &str) -> Reply {
        let ledger = self.ledger(patient_id).await;
        let procedure_ids: Vec<Value> = ledger["uncharged"]
            .as_array()
            .unwrap()
            .iter()
            .map(|procedure| procedure["procedure_id"].clone())
            .collect();
        self.post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": key, "procedure_ids": procedure_ids }),
        )
        .await
    }

    async fn pay(&self, patient_id: &str, key: &str, tender: &str, amount_cents: i64) -> Reply {
        self.post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({ "idempotency_key": key, "tender": tender, "amount_cents": amount_cents }),
        )
        .await
    }
}

fn fee_total(ledger: &Value) -> i64 {
    ledger["uncharged"]
        .as_array()
        .unwrap()
        .iter()
        .map(|procedure| procedure["fee_cents"].as_i64().unwrap())
        .sum()
}

fn row_of_kind<'a>(ledger: &'a Value, kind: &str) -> Vec<&'a Value> {
    ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == kind)
        .collect()
}

#[tokio::test]
async fn the_ledger_of_the_seeded_patient_shows_the_credit_the_rows_and_a_zero_balance() {
    let desk = desk().await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], 0);
    assert_eq!(ledger["patient_due_cents"], 0);
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["credit_cents"], SEEDED_CREDIT);
    assert_eq!(ledger["applicable_credit_cents"], 0);
    assert_eq!(ledger["pending_claims"], json!([]));
    assert_eq!(ledger["uncharged"], json!([]));
    let kinds: Vec<&str> = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec!["charge", "payment", "unapplied", "insurance_payment"]
    );
    let charge = &ledger["rows"][0];
    assert_eq!(charge["code"], "DEMO-RCT");
    assert_eq!(charge["tooth"], "30");
    assert_eq!(charge["provider"], "Dr. Naomi Abernathy");
    assert_eq!(charge["amount_cents"], SEEDED_CREDIT);
    let payment = &ledger["rows"][1];
    assert_eq!(payment["tender"], "card");
    assert_eq!(payment["refundable_cents"], SEEDED_CREDIT);
    assert_eq!(payment["entry_total_cents"], SEEDED_CREDIT);
}

#[tokio::test]
async fn the_ledger_rows_carry_the_entry_state_and_the_actions_the_server_allows() {
    let desk = desk().await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    let rows: Vec<Value> = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!([
                row["kind"],
                row["entry_state"],
                row["reverses_id"],
                row["allowed_actions"]
            ])
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            json!(["charge", "standing", null, ["reverse"]]),
            json!(["payment", "standing", null, ["reverse", "refund"]]),
            json!(["unapplied", "standing", null, []]),
            json!(["insurance_payment", "standing", null, []]),
        ]
    );
}

#[tokio::test]
async fn reading_the_ledger_without_a_session_is_401_and_without_the_permission_is_403_with_a_denied_row()
 {
    let desk = desk().await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let anonymous = send(
        &desk.app,
        request(
            Method::GET,
            &format!("/api/patients/{patient_id}/ledger"),
            None,
            None,
        ),
    )
    .await
    .0;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    let bare = desk_as(BARE_USER).await;
    let patient_id = bare.patient(MONEY_CHART_NUMBER).await;
    let reply = bare
        .get(&format!("/api/patients/{patient_id}/ledger"))
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(
        bare.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'patient_ledger' \
             AND outcome = 'denied' AND permission = 'money.view_ledger'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn the_ledger_of_an_unknown_patient_is_404() {
    let desk = desk().await;
    let reply = desk.get(&format!("/api/patients/{MISSING}/ledger")).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn posting_charges_takes_the_fee_from_the_default_schedule_and_clears_the_uncharged_list() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let before = desk.ledger(&patient_id).await;
    let expected = fee_total(&before);
    let count = before["uncharged"].as_array().unwrap().len();
    assert!(count > 1);
    assert!(expected > 0);
    let reply = desk.charge_all(&patient_id, "charges").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["entry_ids"].as_array().unwrap().len(), count);
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["uncharged"], json!([]));
    assert_eq!(after["balance_cents"], expected);
    assert_eq!(after["patient_due_cents"], expected);
    assert_eq!(row_of_kind(&after, "charge").len(), count);
}

#[tokio::test]
async fn posting_charges_is_all_or_nothing_when_one_procedure_has_no_fee() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.execute("DELETE FROM fee WHERE procedure_code_id = (SELECT id FROM procedurecode WHERE code = 'DEMO-CRN')")
        .await;
    let before = desk.ledger(&patient_id).await;
    let seeded_charges = desk
        .count("SELECT COUNT(*) FROM command WHERE operation = 'post_charge'")
        .await;
    let reply = desk.charge_all(&patient_id, "charges").await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "no_fee");
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["uncharged"], before["uncharged"]);
    assert_eq!(after["rows"], json!([]));
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM command WHERE operation = 'post_charge'")
            .await,
        seeded_charges
    );
}

#[tokio::test]
async fn posting_charges_repeated_with_the_same_key_replays_and_a_different_body_is_409() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let first = desk.charge_all(&patient_id, "charges").await;
    assert_eq!(first.status, StatusCode::OK);
    let entries = desk
        .count("SELECT COUNT(*) FROM journal_entry WHERE source IS NULL")
        .await;
    let procedure_ids: Vec<Value> = row_of_kind(&desk.ledger(&patient_id).await, "charge")
        .iter()
        .map(|row| row["procedure_id"].clone())
        .collect();
    let replay = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "charges", "procedure_ids": procedure_ids }),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK);
    let reused = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "charges", "procedure_ids": [procedure_ids[0]] }),
        )
        .await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.error(), "idempotency_key_reused");
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM journal_entry WHERE source IS NULL")
            .await,
        entries
    );
}

#[tokio::test]
async fn posting_charges_names_the_refusal_for_a_charged_procedure_and_a_closed_period() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    let first = ledger["uncharged"][0]["procedure_id"].clone();
    desk.post(
        &format!("/api/patients/{patient_id}/charges"),
        json!({ "idempotency_key": "one", "procedure_ids": [first] }),
    )
    .await;
    let again = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "two", "procedure_ids": [first] }),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "procedure_already_charged");
    assert_eq!(again.message(), "This procedure has already been charged.");
    desk.execute("UPDATE practice SET closed_through = '2999-01-01'")
        .await;
    let second = ledger["uncharged"][1]["procedure_id"].clone();
    let closed = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "three", "procedure_ids": [second] }),
        )
        .await;
    assert_eq!(closed.status, StatusCode::CONFLICT);
    assert_eq!(closed.error(), "period_closed");
    assert_eq!(
        closed.message(),
        "The books are closed through Jan 1, so nothing can be posted on or before that day."
    );
}

#[tokio::test]
async fn posting_charges_needs_a_non_empty_list_a_key_and_the_money_charge_permission() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let empty = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "k", "procedure_ids": [] }),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    let keyless = desk
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "", "procedure_ids": ["x"] }),
        )
        .await;
    assert_eq!(keyless.error(), "empty_idempotency_key");
    let bare = desk_as(BARE_USER).await;
    let patient_id = bare.patient(UNCHARGED_CHART_NUMBER).await;
    let procedure_id = bare.procedure_of(&patient_id).await;
    let denied = bare
        .post(
            &format!("/api/patients/{patient_id}/charges"),
            json!({ "idempotency_key": "k", "procedure_ids": [procedure_id] }),
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        bare.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_charge' \
             AND outcome = 'denied' AND permission = 'money.charge'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn a_card_and_an_hsa_payment_allocate_oldest_first_and_report_the_remaining_balance() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let total = fee_total(&desk.ledger(&patient_id).await);
    desk.charge_all(&patient_id, "charges").await;
    let card = desk.pay(&patient_id, "card", "card", 40_000).await;
    assert_eq!(card.status, StatusCode::OK);
    let card = card.json();
    assert_eq!(card["allocated_cents"], 40_000);
    assert_eq!(card["credit_cents"], 0);
    assert_eq!(card["balance_after_cents"], total - 40_000);
    let hsa = desk
        .pay(&patient_id, "hsa", "hsa", total - 40_000)
        .await
        .json();
    assert_eq!(hsa["balance_after_cents"], 0);
    let ledger = desk.ledger(&patient_id).await;
    let tenders: Vec<&str> = row_of_kind(&ledger, "payment")
        .iter()
        .map(|row| row["tender"].as_str().unwrap())
        .collect();
    assert_eq!(tenders, vec!["card", "hsa"]);
    assert_eq!(ledger["balance_cents"], 0);
}

#[tokio::test]
async fn a_financing_payment_posts_with_its_company_and_the_ledger_row_names_it() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let total = fee_total(&desk.ledger(&patient_id).await);
    assert!(total > 20_000);
    let financed = total - 10_000;
    desk.charge_all(&patient_id, "charges").await;
    let posted = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "financing",
                "tender": "financing",
                "amount_cents": financed,
                "source": "CareCredit",
            }),
        )
        .await;
    assert_eq!(posted.status, StatusCode::OK);
    let taken = posted.json();
    assert_eq!(taken["allocated_cents"], financed);
    assert_eq!(taken["credit_cents"], 0);
    assert_eq!(taken["balance_after_cents"], 10_000);
    let ledger = desk.ledger(&patient_id).await;
    assert_eq!(ledger["balance_cents"], 10_000);
    assert_eq!(ledger["patient_due_cents"], 10_000);
    let payments = row_of_kind(&ledger, "payment");
    assert_eq!(payments.len(), 1);
    assert_eq!(payments[0]["tender"], json!("financing"));
    assert_eq!(payments[0]["payer"], json!("CareCredit"));
    assert_eq!(payments[0]["amount_cents"], json!(financed));
}

#[tokio::test]
async fn a_financing_payment_replays_on_the_same_key_and_a_different_company_is_409() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.charge_all(&patient_id, "charges").await;
    let first = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "fin-key",
                "tender": "financing",
                "amount_cents": 40_000,
                "source": "CareCredit",
            }),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let first_id = first.json()["receipt_id"].as_str().unwrap().to_string();
    let replay = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "fin-key",
                "tender": "financing",
                "amount_cents": 40_000,
                "source": "CareCredit",
            }),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json()["receipt_id"], first_id);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM receipt WHERE method = 'financing'")
            .await,
        1
    );
    let changed = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "fin-key",
                "tender": "financing",
                "amount_cents": 40_000,
                "source": "Alphaeon",
            }),
        )
        .await;
    assert_eq!(changed.status, StatusCode::CONFLICT);
    assert_eq!(changed.error(), "idempotency_key_reused");
}

#[tokio::test]
async fn a_payment_above_the_balance_leaves_the_rest_as_credit() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let total = fee_total(&desk.ledger(&patient_id).await);
    desk.charge_all(&patient_id, "charges").await;
    let paid = desk
        .pay(&patient_id, "cash", "cash", total + 5_000)
        .await
        .json();
    assert_eq!(paid["allocated_cents"], total);
    assert_eq!(paid["credit_cents"], 5_000);
    assert_eq!(paid["balance_after_cents"], 0);
    assert_eq!(desk.ledger(&patient_id).await["credit_cents"], 5_000);
}

#[tokio::test]
async fn a_payment_replays_on_the_same_key_and_refuses_a_different_body() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.charge_all(&patient_id, "charges").await;
    let first = desk.pay(&patient_id, "card", "card", 40_000).await.json();
    let replay = desk.pay(&patient_id, "card", "card", 40_000).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json()["receipt_id"], first["receipt_id"]);
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM receipt WHERE payer_kind = 'person' AND amount_cents = 40000"
        )
        .await,
        1
    );
    let reused = desk.pay(&patient_id, "card", "card", 41_000).await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.error(), "idempotency_key_reused");
}

#[tokio::test]
async fn a_payment_names_each_refusal() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.charge_all(&patient_id, "charges").await;
    let unknown = desk.pay(&patient_id, "visa", "visa", 1_000).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.error(), "unknown_tender");
    let zero = desk.pay(&patient_id, "zero", "cash", 0).await;
    assert_eq!(zero.status, StatusCode::CONFLICT);
    assert_eq!(zero.error(), "amount_not_positive");
    assert_eq!(zero.message(), "Enter an amount above $0.00.");
    let procedure_id = desk.ledger(&patient_id).await["rows"][0]["procedure_id"].clone();
    let fee = desk.ledger(&patient_id).await["rows"][0]["amount_cents"]
        .as_i64()
        .unwrap();
    let over_open = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "over-open",
                "tender": "cash",
                "amount_cents": fee + 1,
                "allocations": [{ "procedure_id": procedure_id, "amount_cents": fee + 1 }],
            }),
        )
        .await;
    assert_eq!(over_open.status, StatusCode::CONFLICT);
    assert_eq!(over_open.error(), "allocation_exceeds_open_balance");
    assert_eq!(
        over_open.message(),
        format!(
            "That charge has only ${}.{:02} still owing, so ${}.{:02} cannot be applied to it.",
            fee / 100,
            fee % 100,
            (fee + 1) / 100,
            (fee + 1) % 100
        )
    );
    let over_receipt = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "over-receipt",
                "tender": "cash",
                "amount_cents": 100,
                "allocations": [{ "procedure_id": procedure_id, "amount_cents": 101 }],
            }),
        )
        .await;
    assert_eq!(over_receipt.status, StatusCode::CONFLICT);
    assert_eq!(over_receipt.error(), "allocations_exceed_receipt");
    assert_eq!(
        over_receipt.message(),
        "The charges to pay add up to $1.01, more than the $1.00 payment."
    );
    let missing_source = desk
        .pay(&patient_id, "fin-missing", "financing", 1_000)
        .await;
    assert_eq!(missing_source.status, StatusCode::CONFLICT);
    assert_eq!(missing_source.error(), "financing_source_required");
    assert_eq!(missing_source.message(), "Name the financing company.");
    let missing_replay = desk
        .pay(&patient_id, "fin-missing", "financing", 1_000)
        .await;
    assert_eq!(missing_replay.status, StatusCode::CONFLICT);
    assert_eq!(missing_replay.error(), "financing_source_required");
    assert_eq!(missing_replay.message(), "Name the financing company.");
    let blank_source = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "fin-blank",
                "tender": "financing",
                "amount_cents": 1_000,
                "source": "   ",
            }),
        )
        .await;
    assert_eq!(blank_source.status, StatusCode::CONFLICT);
    assert_eq!(blank_source.error(), "financing_source_required");
    assert_eq!(blank_source.message(), "Name the financing company.");
    let card_source = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "card-source",
                "tender": "card",
                "amount_cents": 1_000,
                "source": "CareCredit",
            }),
        )
        .await;
    assert_eq!(card_source.status, StatusCode::CONFLICT);
    assert_eq!(card_source.error(), "source_needs_financing");
    assert_eq!(
        card_source.message(),
        "Only a financing payment names a financing company."
    );
    let unknown_field = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "unknown-field",
                "tender": "financing",
                "amount_cents": 1_000,
                "source": "CareCredit",
                "lender": "CareCredit",
            }),
        )
        .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM receipt").await,
        SEEDED_RECEIPTS
    );
}

#[tokio::test]
async fn a_payment_without_money_receive_is_403_with_a_denied_row() {
    let desk = desk_as(BARE_USER).await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let reply = desk.pay(&patient_id, "card", "card", 1_000).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' \
             AND outcome = 'denied' AND permission = 'money.receive'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn unapplying_frees_the_charge_and_refuses_a_missing_reason_and_a_second_unapply() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.charge_all(&patient_id, "charges").await;
    desk.pay(&patient_id, "card", "card", 40_000).await;
    let ledger = desk.ledger(&patient_id).await;
    let applied = row_of_kind(&ledger, "credit_applied");
    assert_eq!(applied[0]["allowed_actions"], json!(["unapply"]));
    let allocation_id = applied[0]["allocation_id"].as_str().unwrap().to_string();
    let applied_cents = applied[0]["amount_cents"].as_i64().unwrap();
    let path = format!("/api/allocations/{allocation_id}/unapply");
    let blank = desk
        .post(&path, json!({ "idempotency_key": "blank", "reason": " " }))
        .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(blank.error(), "reason_required");
    assert_eq!(blank.message(), "Enter a reason.");
    let balance_before = ledger["balance_cents"].as_i64().unwrap();
    let done = desk
        .post(
            &path,
            json!({ "idempotency_key": "unapply", "reason": "wrong charge" }),
        )
        .await;
    assert_eq!(done.status, StatusCode::OK);
    assert!(done.json()["entry_id"].is_string());
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["balance_cents"], balance_before + applied_cents);
    assert_eq!(after["credit_cents"], applied_cents);
    assert_eq!(row_of_kind(&after, "unapplied").len(), 1);
    assert_eq!(
        row_of_kind(&after, "unapplied")[0]["reason"],
        "wrong charge"
    );
    let replay = desk
        .post(
            &path,
            json!({ "idempotency_key": "unapply", "reason": "wrong charge" }),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK);
    let reused = desk
        .post(
            &path,
            json!({ "idempotency_key": "unapply", "reason": "other" }),
        )
        .await;
    assert_eq!(reused.error(), "idempotency_key_reused");
    let again = desk
        .post(
            &path,
            json!({ "idempotency_key": "again", "reason": "wrong charge" }),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "allocation_already_reversed");
    assert_eq!(
        again.message(),
        "That payment was already taken off the charge."
    );
}

#[tokio::test]
async fn unapplying_an_unknown_allocation_is_404_and_without_money_receive_is_403() {
    let desk = desk().await;
    let unknown = desk
        .post(
            &format!("/api/allocations/{MISSING}/unapply"),
            json!({ "idempotency_key": "k", "reason": "r" }),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let bare = desk_as(BARE_USER).await;
    let denied = bare
        .post(
            &format!("/api/allocations/{MISSING}/unapply"),
            json!({ "idempotency_key": "k", "reason": "r" }),
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        bare.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'unapply_allocation' \
             AND outcome = 'denied' AND permission = 'money.receive'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn the_office_manager_refunds_the_seeded_credit_and_the_ledger_returns_to_zero() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    let receipt_id = row_of_kind(&ledger, "payment")[0]["receipt_id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/api/receipts/{receipt_id}/refund");
    let refunded = desk
        .post(
            &path,
            json!({
                "idempotency_key": "refund",
                "amount_cents": SEEDED_CREDIT,
                "tender": "check",
                "reason": "payer paid in full",
            }),
        )
        .await;
    assert_eq!(refunded.status, StatusCode::OK);
    assert!(refunded.json()["refund_id"].is_string());
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["credit_cents"], 0);
    assert_eq!(after["balance_cents"], 0);
    let refund_rows = row_of_kind(&after, "refund");
    assert_eq!(refund_rows.len(), 1);
    assert_eq!(refund_rows[0]["tender"], "check");
    assert_eq!(refund_rows[0]["amount_cents"], SEEDED_CREDIT);
    assert_eq!(
        row_of_kind(&after, "payment")[0]["refundable_cents"],
        Value::Null
    );
    let replay = desk
        .post(
            &path,
            json!({
                "idempotency_key": "refund",
                "amount_cents": SEEDED_CREDIT,
                "tender": "check",
                "reason": "payer paid in full",
            }),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), refunded.json());
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM refund").await,
        SEEDED_REFUNDS + 1
    );
}

#[tokio::test]
async fn a_refund_names_each_refusal_and_writes_nothing() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    let receipt_id = row_of_kind(&ledger, "payment")[0]["receipt_id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/api/receipts/{receipt_id}/refund");
    let body = |key: &str, amount: i64, tender: &str, reason: &str| json!({ "idempotency_key": key, "amount_cents": amount, "tender": tender, "reason": reason });
    let above = desk
        .post(&path, body("above", SEEDED_CREDIT + 1, "check", "why"))
        .await;
    assert_eq!(above.status, StatusCode::CONFLICT);
    assert_eq!(above.error(), "refund_exceeds_credit");
    assert_eq!(
        above.message(),
        "Only $732.50 can be refunded, not $732.51."
    );
    let unreasoned = desk.post(&path, body("blank", 100, "check", "")).await;
    assert_eq!(unreasoned.error(), "reason_required");
    assert_eq!(unreasoned.message(), "Enter a reason.");
    let tender = desk.post(&path, body("tender", 100, "visa", "why")).await;
    assert_eq!(tender.status, StatusCode::BAD_REQUEST);
    assert_eq!(tender.error(), "unknown_tender");
    let carrier_receipt = row_of_kind(&ledger, "insurance_payment")[0]["receipt_id"]
        .as_str()
        .unwrap()
        .to_string();
    let carrier = desk
        .post(
            &format!("/api/receipts/{carrier_receipt}/refund"),
            body("carrier", 100, "check", "why"),
        )
        .await;
    assert_eq!(carrier.error(), "not_a_patient_receipt");
    assert_eq!(
        carrier.message(),
        "Only a payment from the patient can be refunded."
    );
    let unknown = desk
        .post(
            &format!("/api/receipts/{MISSING}/refund"),
            body("unknown", 100, "check", "why"),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM refund").await,
        SEEDED_REFUNDS
    );
    assert_eq!(
        desk.ledger(&patient_id).await["credit_cents"],
        SEEDED_CREDIT
    );
}

#[tokio::test]
async fn a_refund_by_someone_without_money_refund_is_403_with_one_denied_row_and_posts_nothing() {
    for user in [DEMO_USER_ID, DEMO_BILLING_USER_ID] {
        let desk = desk_as(user).await;
        let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
        let ledger = desk.ledger(&patient_id).await;
        let receipt_id = row_of_kind(&ledger, "payment")[0]["receipt_id"]
            .as_str()
            .unwrap()
            .to_string();
        let denied = desk
            .post(
                &format!("/api/receipts/{receipt_id}/refund"),
                json!({
                    "idempotency_key": "refund",
                    "amount_cents": 100,
                    "tender": "check",
                    "reason": "why",
                }),
            )
            .await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert_eq!(
            desk.count(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'refund_receipt' \
                 AND outcome = 'denied' AND permission = 'money.refund'"
            )
            .await,
            1
        );
        assert_eq!(
            desk.count("SELECT COUNT(*) FROM refund").await,
            SEEDED_REFUNDS
        );
    }
}

#[tokio::test]
async fn a_refund_in_a_closed_period_is_409_period_closed() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let ledger = desk.ledger(&patient_id).await;
    let receipt_id = row_of_kind(&ledger, "payment")[0]["receipt_id"]
        .as_str()
        .unwrap()
        .to_string();
    desk.execute("UPDATE practice SET closed_through = '2999-01-01'")
        .await;
    let closed = desk
        .post(
            &format!("/api/receipts/{receipt_id}/refund"),
            json!({
                "idempotency_key": "refund",
                "amount_cents": 100,
                "tender": "check",
                "reason": "why",
            }),
        )
        .await;
    assert_eq!(closed.status, StatusCode::CONFLICT);
    assert_eq!(closed.error(), "period_closed");
    assert_eq!(
        closed.message(),
        "The books are closed through Jan 1, so nothing can be posted on or before that day."
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM refund").await,
        SEEDED_REFUNDS
    );
}

const DENIED_RECEIPTS: &str = "SELECT COUNT(*) FROM audit_event WHERE action = 'post_receipt' \
     AND outcome = 'denied' AND permission = 'money.receive'";
const DENIED_CHARGES: &str = "SELECT COUNT(*) FROM audit_event WHERE action = 'post_charge' \
     AND outcome = 'denied' AND permission = 'money.charge'";

#[tokio::test]
async fn a_payment_without_money_receive_is_403_with_one_denied_row_for_existing_unknown_and_malformed_patients()
 {
    let desk = desk_as(BARE_USER).await;
    let existing = desk.patient(UNCHARGED_CHART_NUMBER).await;
    for (index, patient_id) in [existing.as_str(), MISSING, "x"].into_iter().enumerate() {
        let reply = desk
            .pay(patient_id, &format!("card-{index}"), "card", 1_000)
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{patient_id}");
        assert_eq!(desk.count(DENIED_RECEIPTS).await, index as i64 + 1);
    }
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM receipt").await,
        SEEDED_RECEIPTS
    );
}

#[tokio::test]
async fn a_payment_for_an_unknown_patient_is_404_for_a_permitted_user() {
    let desk = desk().await;
    for patient_id in [MISSING, "x"] {
        let reply = desk.pay(patient_id, "card", "card", 1_000).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{patient_id}");
    }
}

#[tokio::test]
async fn posting_charges_without_money_charge_is_403_with_one_denied_row_for_every_kind_of_id() {
    let desk = desk_as(BARE_USER).await;
    let existing = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let other = desk.patient(MONEY_CHART_NUMBER).await;
    let foreign = desk.procedure_of(&other).await;
    let own = desk.procedure_of(&existing).await;
    let attempts = [
        (existing.as_str(), foreign.as_str()),
        (existing.as_str(), MISSING),
        (MISSING, own.as_str()),
        ("x", own.as_str()),
    ];
    for (index, (patient_id, procedure_id)) in attempts.into_iter().enumerate() {
        let reply = desk
            .post(
                &format!("/api/patients/{patient_id}/charges"),
                json!({ "idempotency_key": format!("k-{index}"), "procedure_ids": [procedure_id] }),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{patient_id} {procedure_id}"
        );
        assert_eq!(desk.count(DENIED_CHARGES).await, index as i64 + 1);
    }
}

#[tokio::test]
async fn posting_charges_for_a_procedure_that_is_not_the_patients_is_404_for_a_permitted_user() {
    let desk = desk().await;
    let existing = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let other = desk.patient(MONEY_CHART_NUMBER).await;
    let foreign = desk.procedure_of(&other).await;
    let entries_before = desk
        .count("SELECT COUNT(*) FROM journal_entry WHERE source IS NULL")
        .await;
    for (patient_id, procedure_id) in [
        (existing.as_str(), foreign.as_str()),
        (MISSING, foreign.as_str()),
    ] {
        let reply = desk
            .post(
                &format!("/api/patients/{patient_id}/charges"),
                json!({ "idempotency_key": "k", "procedure_ids": [procedure_id] }),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{patient_id}");
    }
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM journal_entry WHERE source IS NULL")
            .await,
        entries_before
    );
}

const BLOCKS: [&str; 6] = [
    "production",
    "adjustments",
    "collections",
    "refunds",
    "deposits",
    "corrections",
];
const DEMO_UNDEPOSITED: i64 = 16_500;
const OVERRIDE_REASON: &str = "Closing the demo day with fees still unbilled";
const DENIED_DEPOSITS: &str = "SELECT COUNT(*) FROM audit_event WHERE action = 'post_deposit' \
     AND outcome = 'denied' AND permission = 'money.deposit'";
const DENIED_SHEETS: &str = "SELECT COUNT(*) FROM audit_event WHERE action = 'day_sheet' \
     AND outcome = 'denied'";

impl Desk {
    async fn office(&self) -> String {
        self.store
            .call(|db| {
                db.conn()
                    .query_row("SELECT id FROM office", [], |row| row.get(0))
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn sheet(&self, query: &str) -> Reply {
        let office = self.office().await;
        self.get(&format!("/api/day-sheet?office_id={office}{query}"))
            .await
    }

    async fn deposit(&self, key: &str, amount_cents: i64, reason: Option<&str>) -> Reply {
        let office = self.office().await;
        self.post(
            "/api/deposits",
            json!({
                "idempotency_key": key,
                "office_id": office,
                "amount_cents": amount_cents,
                "reason": reason,
            }),
        )
        .await
    }

    async fn entry_of_command(&self, key: &'static str) -> String {
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT journal_entry.id FROM journal_entry \
                         JOIN command ON command.id = journal_entry.command_id \
                         WHERE command.idempotency_key = ?1",
                        [key],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn reverse(&self, entry_id: &str, key: &str) -> Reply {
        self.post(
            &format!("/api/journal-entries/{entry_id}/reverse"),
            json!({ "idempotency_key": key }),
        )
        .await
    }
}

fn block_cents(sheet: &Value, block: &str) -> (i64, i64) {
    let lines = sheet[block]["lines"].as_array().unwrap();
    (
        sheet[block]["total_cents"].as_i64().unwrap(),
        lines
            .iter()
            .map(|line| line["cents"].as_i64().unwrap())
            .sum(),
    )
}

#[tokio::test]
async fn the_manager_reads_the_demo_day_sheet_with_every_block_filled_and_every_total_equal_to_its_lines()
 {
    let desk = desk_as(OFFICE_MANAGER).await;
    let reply = desk.sheet("").await;
    assert_eq!(reply.status, StatusCode::OK);
    let sheet = reply.json();
    for block in BLOCKS {
        assert!(
            !sheet[block]["lines"].as_array().unwrap().is_empty(),
            "{block}"
        );
        let (total, summed) = block_cents(&sheet, block);
        assert_eq!(total, summed, "{block}");
    }
    assert_eq!(sheet["office_id"], desk.office().await);
    assert_eq!(sheet["closed"], false);
    assert_eq!(sheet["closed_through"], serde_json::Value::Null);
    assert_eq!(sheet["production"]["total_cents"], 398_250);
    assert_eq!(sheet["adjustments"]["total_cents"], 27_000);
    assert_eq!(
        sheet["adjustments"]["lines"][0]["account_role"],
        "contractual_write_off"
    );
    assert_eq!(sheet["collections"]["total_cents"], 176_500);
    let tenders: Vec<&str> = sheet["collections"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["tender"].as_str().unwrap())
        .collect();
    assert_eq!(tenders, vec!["card", "cash", "check"]);
    assert_eq!(sheet["refunds"]["total_cents"], 5_000);
    assert_eq!(sheet["deposits"]["total_cents"], 150_000);
    let held_back = sheet["deposits"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["reason"] == "Insurer check held for the next bank run")
        .unwrap();
    assert_eq!(held_back["cents"], 76_750);
    assert_eq!(held_back["undeposited_cents"], 93_250);
    let card_settled = sheet["deposits"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["reason"].is_null())
        .unwrap();
    assert_eq!(card_settled["cents"], 73_250);
    assert_eq!(card_settled["undeposited_cents"], 73_250);
    assert_eq!(sheet["corrections"]["total_cents"], 10_000);
    assert_eq!(sheet["net_production_cents"], 371_250);
    assert_eq!(sheet["undeposited_cents"], DEMO_UNDEPOSITED);
    let reversal = &sheet["corrections"]["lines"][0];
    assert!(reversal["entry_id"].is_string());
    assert!(reversal["reverses_id"].is_string());
    assert_eq!(reversal["kind"], "payment");
}

#[tokio::test]
async fn a_day_sheet_for_a_day_with_nothing_posted_is_empty_and_echoes_the_day() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let sheet = desk.sheet("&day=2000-01-01").await.json();
    assert_eq!(sheet["day"], "2000-01-01");
    for block in BLOCKS {
        assert_eq!(sheet[block]["total_cents"], 0, "{block}");
        assert!(sheet[block]["lines"].as_array().unwrap().is_empty());
    }
    assert_eq!(sheet["undeposited_cents"], 0);
}

#[tokio::test]
async fn a_day_sheet_names_a_bad_day_a_missing_session_and_an_unknown_office() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let bad_day = desk.sheet("&day=yesterday").await;
    assert_eq!(bad_day.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_day.error(), "invalid_date");
    let unknown = desk
        .get(&format!("/api/day-sheet?office_id={MISSING}"))
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let (anonymous, _) = send(
        &desk.app,
        request(Method::GET, "/api/day-sheet?office_id=x", None, None),
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_day_sheet_without_the_report_permissions_is_403_with_one_denied_row_for_any_office_id() {
    for user in [BARE_USER, DEMO_USER_ID] {
        let desk = desk_as(user).await;
        let office = desk.office().await;
        for (index, office_id) in [office.as_str(), MISSING, "x"].into_iter().enumerate() {
            let reply = desk
                .get(&format!("/api/day-sheet?office_id={office_id}"))
                .await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{user} {office_id}");
            assert_eq!(desk.count(DENIED_SHEETS).await, index as i64 + 1);
        }
    }
}

#[tokio::test]
async fn depositing_all_the_undeposited_funds_needs_no_reason_and_empties_the_balance() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let deposited = desk.deposit("deposit-all", DEMO_UNDEPOSITED, None).await;
    assert_eq!(deposited.status, StatusCode::OK);
    let entry_id = deposited.json()["entry_id"].as_str().unwrap().to_string();
    let sheet = desk.sheet("").await.json();
    assert_eq!(sheet["undeposited_cents"], 0);
    assert_eq!(sheet["deposits"]["total_cents"], 150_000 + DEMO_UNDEPOSITED);
    let line = sheet["deposits"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["entry_id"] == entry_id.as_str())
        .unwrap()
        .clone();
    assert_eq!(line["cents"], DEMO_UNDEPOSITED);
    assert_eq!(line["reason"], Value::Null);
    let replay = desk.deposit("deposit-all", DEMO_UNDEPOSITED, None).await;
    assert_eq!(replay.json(), deposited.json());
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM deposit").await,
        SEEDED_DEPOSITS + 1
    );
}

#[tokio::test]
async fn a_short_deposit_with_a_reason_is_stored_with_the_reason() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let deposited = desk
        .deposit("short", 10_000, Some("Cash kept for change"))
        .await;
    assert_eq!(deposited.status, StatusCode::OK);
    let sheet = desk.sheet("").await.json();
    let reasons: Vec<&str> = sheet["deposits"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|line| line["reason"].as_str())
        .collect();
    assert!(reasons.contains(&"Cash kept for change"));
    assert_eq!(sheet["undeposited_cents"], DEMO_UNDEPOSITED - 10_000);
}

#[tokio::test]
async fn a_deposit_names_each_refusal_with_its_amounts_and_writes_nothing() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let entries = desk.count("SELECT COUNT(*) FROM journal_entry").await;
    let short = desk.deposit("short", 10_000, None).await;
    assert_eq!(short.status, StatusCode::CONFLICT);
    assert_eq!(short.error(), "deposit_reason_required");
    assert_eq!(
        short.message(),
        "The deposit of $100.00 differs from the $165.00 waiting to be deposited. Enter a reason."
    );
    let over = desk
        .deposit("over", DEMO_UNDEPOSITED + 1, Some("counted twice"))
        .await;
    assert_eq!(over.status, StatusCode::CONFLICT);
    assert_eq!(over.error(), "exceeds_undeposited");
    assert_eq!(
        over.message(),
        "Only $165.00 is waiting to be deposited, so $165.01 cannot be deposited."
    );
    let zero = desk.deposit("zero", 0, Some("nothing")).await;
    assert_eq!(zero.status, StatusCode::CONFLICT);
    assert_eq!(zero.error(), "amount_not_positive");
    assert_eq!(zero.message(), "Enter an amount above $0.00.");
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM journal_entry").await,
        entries
    );
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM deposit").await,
        SEEDED_DEPOSITS
    );
}

#[tokio::test]
async fn a_deposit_by_someone_without_money_deposit_is_403_with_one_denied_row_and_posts_nothing() {
    let desk = desk().await;
    let reply = desk.deposit("front-desk", 100, Some("why")).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(desk.count(DENIED_DEPOSITS).await, 1);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM deposit").await,
        SEEDED_DEPOSITS
    );
}

#[tokio::test]
async fn a_deposit_needs_a_key_a_well_formed_body_and_a_known_office() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let office = desk.office().await;
    let no_key = desk.deposit("", 100, Some("why")).await;
    assert_eq!(no_key.status, StatusCode::BAD_REQUEST);
    let malformed = desk
        .post(
            "/api/deposits",
            json!({ "idempotency_key": "k", "office_id": office }),
        )
        .await;
    assert_eq!(malformed.status, StatusCode::BAD_REQUEST);
    let unknown = desk
        .post(
            "/api/deposits",
            json!({ "idempotency_key": "k", "office_id": MISSING, "amount_cents": 100, "reason": "why" }),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn closing_the_books_through_today_locks_the_day_and_the_deposit_refusal_names_the_date() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let today = desk.sheet("").await.json()["day"]
        .as_str()
        .unwrap()
        .to_string();
    let closed = desk
        .post(
            "/api/close-period",
            json!({ "idempotency_key": "close", "through": today, "override_reason": OVERRIDE_REASON }),
        )
        .await;
    assert_eq!(closed.status, StatusCode::OK);
    assert_eq!(closed.json()["closed_through"], today.as_str());
    assert_eq!(desk.sheet("").await.json()["closed"], true);
    assert_eq!(
        desk.sheet("").await.json()["closed_through"],
        today.as_str()
    );
    let refused = desk.deposit("late", DEMO_UNDEPOSITED, None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "period_closed");
    assert_eq!(
        refused.message(),
        format!(
            "The books are closed through {}, so nothing can be posted on or before that day.",
            prakari::dates::month_day_text(prakari::dates::parse_date(&today).unwrap())
        )
    );
}

#[tokio::test]
async fn closing_the_books_refuses_a_future_day_a_backward_move_and_a_bad_date() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let today = desk.sheet("").await.json()["day"]
        .as_str()
        .unwrap()
        .to_string();
    let close = |key: &'static str, through: String| {
        desk.post(
            "/api/close-period",
            json!({ "idempotency_key": key, "through": through, "override_reason": OVERRIDE_REASON }),
        )
    };
    let future = close("future", "2999-01-01".to_string()).await;
    assert_eq!(future.status, StatusCode::CONFLICT);
    assert_eq!(future.error(), "closed_through_in_the_future");
    assert_eq!(
        future.message(),
        "The books cannot be closed through a day that has not happened yet."
    );
    assert_eq!(close("today", today).await.status, StatusCode::OK);
    let backward = close("backward", "2000-01-01".to_string()).await;
    assert_eq!(backward.status, StatusCode::CONFLICT);
    assert_eq!(backward.error(), "closed_through_moves_backward");
    assert_eq!(
        backward.message(),
        "The books are already closed past that day."
    );
    let bad = close("bad", "soon".to_string()).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.error(), "invalid_date");
}

#[tokio::test]
async fn closing_the_books_without_money_close_period_is_403_and_leaves_them_open() {
    let desk = desk().await;
    let reply = desk
        .post(
            "/api/close-period",
            json!({ "idempotency_key": "close", "through": "2000-01-01" }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(
        desk.count("SELECT COUNT(*) FROM practice WHERE closed_through IS NOT NULL")
            .await,
        0
    );
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'close_period' \
             AND outcome = 'denied' AND permission = 'money.close_period'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn a_front_desk_reversal_of_its_own_payment_posts_a_correction_dated_today_and_a_second_is_refused()
 {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let paid = desk.pay(&patient_id, "cash", "cash", 1_000).await;
    assert_eq!(paid.status, StatusCode::OK);
    let receipt_id = paid.json()["receipt_id"].as_str().unwrap().to_string();
    let entry_id: String = desk
        .store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT journal_entry.id FROM receipt \
                     JOIN journal_entry ON journal_entry.command_id = receipt.command_id \
                     WHERE receipt.id = ?1",
                    [receipt_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let reversed = desk.reverse(&entry_id, "reverse").await;
    assert_eq!(reversed.status, StatusCode::OK);
    let reversal_id = reversed.json()["entry_id"].as_str().unwrap().to_string();
    let dated: (String, String) = desk
        .store
        .call({
            let (entry_id, reversal_id) = (entry_id.clone(), reversal_id.clone());
            move |db| {
                let on = |id: &str| -> String {
                    db.conn()
                        .query_row(
                            "SELECT occurred_on FROM journal_entry WHERE id = ?1",
                            [id],
                            |row| row.get(0),
                        )
                        .unwrap()
                };
                (on(&entry_id), on(&reversal_id))
            }
        })
        .await
        .unwrap();
    assert_eq!(dated.0, dated.1);
    let again = desk.reverse(&entry_id, "reverse-again").await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "entry_already_reversed");
    assert_eq!(again.message(), "That entry was already reversed.");
    let of_reversal = desk.reverse(&reversal_id, "reverse-reversal").await;
    assert_eq!(of_reversal.status, StatusCode::CONFLICT);
    assert_eq!(of_reversal.error(), "reversal_is_terminal");
    assert_eq!(
        of_reversal.message(),
        "A reversal cannot itself be reversed."
    );
}

#[tokio::test]
async fn a_front_desk_reversing_an_unknown_or_someone_elses_entry_is_403_with_a_denied_row_each() {
    let desk = desk().await;
    let billing_entry = desk.entry_of_command("demo-money-charge").await;
    for (index, entry_id) in [MISSING, billing_entry.as_str(), "x"]
        .into_iter()
        .enumerate()
    {
        let reply = desk.reverse(entry_id, &format!("attempt-{index}")).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{entry_id}");
        assert_eq!(
            desk.count(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE action = 'reverse_entry' AND outcome = 'denied'"
            )
            .await,
            index as i64 + 1
        );
    }
}

#[tokio::test]
async fn a_forbidden_reverse_says_the_caller_may_not_reverse_the_entry_and_the_same_for_a_missing_one()
 {
    let desk = desk().await;
    let billing_entry = desk.entry_of_command("demo-money-charge").await;
    for (index, entry_id) in [MISSING, billing_entry.as_str()].into_iter().enumerate() {
        let reply = desk.reverse(entry_id, &format!("sentence-{index}")).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{entry_id}");
        assert_eq!(reply.error(), "forbidden");
        assert_eq!(
            reply.message(),
            "You are not allowed to reverse this entry."
        );
    }
}

#[tokio::test]
async fn the_manager_reversing_an_unknown_entry_is_404() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let reply = desk.reverse(MISSING, "unknown").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_manager_reverses_any_entry_but_not_one_that_has_its_own_undo() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let own_state = desk.entry_of_command("demo-money-unapply").await;
    let refused = desk.reverse(&own_state, "own-state").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "entry_has_its_own_state");
    assert_eq!(
        refused.message(),
        "That entry belongs to a payment step with its own undo. Undo it from the payment."
    );
    let billing_entry = desk.entry_of_command("demo-money-receipt").await;
    let reversed = desk.reverse(&billing_entry, "any").await;
    assert_eq!(reversed.status, StatusCode::OK);
}

#[tokio::test]
async fn reversing_a_carrier_payment_entry_is_409_with_a_sentence_pointing_at_the_claim() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let carrier_entry = desk.entry_of_command("demo-money-insurer").await;
    let refused = desk.reverse(&carrier_entry, "carrier").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.error(), "claim_entry_belongs_to_claims");
    assert_eq!(
        refused.message(),
        "That entry belongs to an insurance claim. Correct it from the claim, not from the patient's ledger."
    );
}

#[tokio::test]
async fn a_reversed_entry_shows_reversed_with_no_actions_and_its_reversal_row_points_at_it() {
    let desk = desk_as(OFFICE_MANAGER).await;
    let patient_id = desk.patient(MONEY_CHART_NUMBER).await;
    let entry = desk.entry_of_command("demo-money-receipt").await;
    let unapply_entry = desk.entry_of_command("demo-money-unapply").await;
    assert_eq!(desk.reverse(&entry, "reverse").await.status, StatusCode::OK);
    let ledger = desk.ledger(&patient_id).await;
    let rows: Vec<Value> = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!([
                row["kind"],
                row["entry_state"],
                row["reverses_id"],
                row["allowed_actions"]
            ])
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            json!(["charge", "standing", null, ["reverse"]]),
            json!(["payment", "reversed", null, []]),
            json!(["unapplied", "reversed", null, []]),
            json!(["insurance_payment", "standing", null, []]),
            json!(["reversal", "reversal", entry, []]),
            json!(["reversal", "reversal", unapply_entry, []]),
        ]
    );
}

#[tokio::test]
async fn reversing_a_receipt_with_an_unapplied_allocation_replies_with_the_receipts_reversal_and_replays_it()
 {
    let desk = desk_as(OFFICE_MANAGER).await;
    let entry = desk.entry_of_command("demo-money-receipt").await;
    let unapply_entry = desk.entry_of_command("demo-money-unapply").await;
    let reply = desk.reverse(&entry, "reverse").await;
    assert_eq!(reply.status, StatusCode::OK);
    let reversal_id = reply.json()["entry_id"].as_str().unwrap().to_string();
    let reversed_by_reply: String = desk
        .store
        .call({
            let reversal_id = reversal_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT reverses_id FROM journal_entry WHERE id = ?1",
                        [reversal_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(reversed_by_reply, entry);
    let replay = desk.reverse(&entry, "reverse").await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json()["entry_id"], reversal_id);
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM journal_entry \
             JOIN command ON command.id = journal_entry.command_id \
             WHERE command.idempotency_key = 'reverse'"
        )
        .await,
        2
    );
    let direct = desk.reverse(&unapply_entry, "direct").await;
    assert_eq!(direct.status, StatusCode::CONFLICT);
    assert_eq!(direct.error(), "entry_already_reversed");
}

#[tokio::test]
async fn a_reversal_in_a_closed_period_is_409_period_closed() {
    let desk = desk_as(OFFICE_MANAGER).await;
    desk.execute("UPDATE practice SET closed_through = '2999-01-01'")
        .await;
    let entry = desk.entry_of_command("demo-money-receipt").await;
    let reply = desk.reverse(&entry, "closed").await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.error(), "period_closed");
}

#[tokio::test]
async fn payment_plan_routes_create_show_on_ledger_update_on_payment_refuse_invalid_and_end() {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    let office_id = desk.office().await;
    let today = desk
        .store
        .call(move |db| prakari::local_time::local_today(db, &office_id).unwrap())
        .await
        .unwrap();
    let first_monthly = prakari::dates::date_text(today + chrono::Duration::days(30));

    let before = desk
        .get(&format!("/api/patients/{patient_id}/ledger"))
        .await;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(before.json()["payment_plan"], Value::Null);

    let bad_date = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-bad-date",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": "not-a-date",
            }),
        )
        .await;
    assert_eq!(bad_date.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_date.error(), "invalid_date");
    assert!(bad_date.json()["message"].is_null());

    let empty_key = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);
    assert_eq!(empty_key.error(), "empty_idempotency_key");
    assert!(empty_key.json()["message"].is_null());

    let stray = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-stray",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
                "extra": true,
            }),
        )
        .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(stray.error(), "malformed_body");
    assert!(stray.json()["message"].is_null());

    let zero_amount = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-zero",
                "total_cents": 0,
                "down_cents": 0,
                "monthly_cents": 20_000,
                "monthly_count": 1,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(zero_amount.status, StatusCode::CONFLICT);
    assert_eq!(zero_amount.error(), "amount_not_positive");
    assert_eq!(zero_amount.message(), "Enter amounts above $0.00.");

    let negative_down = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-negative-down",
                "total_cents": 20_000,
                "down_cents": -1,
                "monthly_cents": 20_000,
                "monthly_count": 1,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(negative_down.status, StatusCode::CONFLICT);
    assert_eq!(negative_down.error(), "amount_not_positive");
    assert_eq!(negative_down.message(), "Enter amounts above $0.00.");

    let no_installments = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-none",
                "total_cents": 100_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 0,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(no_installments.status, StatusCode::CONFLICT);
    assert_eq!(no_installments.error(), "plan_no_installments");
    assert_eq!(
        no_installments.message(),
        "A plan needs at least one monthly payment."
    );

    let too_many = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-too-many",
                "total_cents": 12_100,
                "down_cents": 0,
                "monthly_cents": 100,
                "monthly_count": 121,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(too_many.status, StatusCode::CONFLICT);
    assert_eq!(too_many.error(), "plan_too_many_installments");
    assert_eq!(
        too_many.message(),
        "A plan can have at most 120 monthly payments."
    );

    let in_the_past = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-past",
                "total_cents": 20_000,
                "down_cents": 0,
                "monthly_cents": 20_000,
                "monthly_count": 1,
                "first_monthly_on": "2000-01-01",
            }),
        )
        .await;
    assert_eq!(in_the_past.status, StatusCode::CONFLICT);
    assert_eq!(in_the_past.error(), "first_payment_in_the_past");
    assert_eq!(
        in_the_past.message(),
        "The first monthly payment cannot be before today."
    );

    let unknown_patient = desk
        .post(
            &format!("/api/patients/{MISSING}/payment-plans"),
            json!({
                "idempotency_key": "pp-unknown-patient",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(unknown_patient.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_patient.error(), "not_found");
    assert!(unknown_patient.json()["message"].is_null());

    let unknown_plan = desk
        .post(
            &format!("/api/payment-plans/{MISSING}/end"),
            json!({ "idempotency_key": "pp-unknown-plan", "reason": "Gone" }),
        )
        .await;
    assert_eq!(unknown_plan.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_plan.error(), "not_found");
    assert!(unknown_plan.json()["message"].is_null());

    let bad_sum = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-sum",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 25_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(bad_sum.status, StatusCode::CONFLICT);
    assert_eq!(bad_sum.error(), "plan_does_not_add_up");
    assert_eq!(
        bad_sum.message(),
        "The down payment and the monthly payments add up to $7000.00, not $5800.00."
    );

    let created = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-create",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK);
    let plan_id = created.json()["payment_plan_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!plan_id.is_empty());

    let duplicate = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-dup",
                "total_cents": 580_000,
                "down_cents": 100_000,
                "monthly_cents": 20_000,
                "monthly_count": 24,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(duplicate.error(), "plan_already_open");
    assert_eq!(
        duplicate.message(),
        "This account already has a payment plan. End it first."
    );

    let reused = desk
        .post(
            &format!("/api/patients/{patient_id}/payment-plans"),
            json!({
                "idempotency_key": "pp-create",
                "total_cents": 40_000,
                "down_cents": 20_000,
                "monthly_cents": 20_000,
                "monthly_count": 1,
                "first_monthly_on": first_monthly,
            }),
        )
        .await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.error(), "idempotency_key_reused");
    assert_eq!(
        reused.message(),
        "That request was already sent with different details. Start it again."
    );

    let ledger = desk
        .get(&format!("/api/patients/{patient_id}/ledger"))
        .await;
    assert_eq!(ledger.status, StatusCode::OK);
    let plan = &ledger.json()["payment_plan"];
    assert_eq!(plan["id"], plan_id);
    assert_eq!(plan["total_cents"], 580_000);
    assert_eq!(plan["paid_cents"], 0);
    assert_eq!(plan["balance_cents"], 580_000);
    assert_eq!(plan["started_on"], prakari::dates::date_text(today));
    assert_eq!(plan["allowed_actions"], json!(["end"]));
    let installments = plan["installments"].as_array().unwrap();
    assert_eq!(installments.len(), 25);
    let first = chrono::NaiveDate::parse_from_str(&first_monthly, "%Y-%m-%d").unwrap();
    for (offset, installment) in installments.iter().enumerate() {
        let (kind, due_on, amount_cents) = if offset == 0 {
            ("down", prakari::dates::date_text(today), 100_000)
        } else {
            let due = first
                .checked_add_months(chrono::Months::new((offset - 1) as u32))
                .unwrap();
            ("monthly", prakari::dates::date_text(due), 20_000)
        };
        assert_eq!(
            installment,
            &json!({
                "position": offset as i64 + 1,
                "kind": kind,
                "due_on": due_on,
                "amount_cents": amount_cents,
                "paid_cents": 0,
                "standing": "due",
            })
        );
    }

    let pay = desk
        .post(
            &format!("/api/patients/{patient_id}/receipts"),
            json!({
                "idempotency_key": "pp-down-pay",
                "tender": "card",
                "amount_cents": 100_000,
            }),
        )
        .await;
    assert_eq!(pay.status, StatusCode::OK);

    let after_pay = desk
        .get(&format!("/api/patients/{patient_id}/ledger"))
        .await;
    let plan_after = &after_pay.json()["payment_plan"];
    assert_eq!(plan_after["paid_cents"], 100_000);
    assert_eq!(plan_after["balance_cents"], 480_000);
    assert_eq!(plan_after["installments"][0]["standing"], "paid");
    assert_eq!(plan_after["installments"][0]["paid_cents"], 100_000);
    assert_eq!(plan_after["installments"][1]["standing"], "due");

    let blank_reason = desk
        .post(
            &format!("/api/payment-plans/{plan_id}/end"),
            json!({ "idempotency_key": "pp-end-blank", "reason": "   " }),
        )
        .await;
    assert_eq!(blank_reason.status, StatusCode::CONFLICT);
    assert_eq!(blank_reason.error(), "reason_required");
    assert_eq!(blank_reason.message(), "Give a reason for ending the plan.");

    let end_stray = desk
        .post(
            &format!("/api/payment-plans/{plan_id}/end"),
            json!({ "idempotency_key": "pp-end-stray", "reason": "done", "extra": 1 }),
        )
        .await;
    assert_eq!(end_stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(end_stray.error(), "malformed_body");
    assert!(end_stray.json()["message"].is_null());

    let end_empty = desk
        .post(
            &format!("/api/payment-plans/{plan_id}/end"),
            json!({ "idempotency_key": "", "reason": "Paid off early" }),
        )
        .await;
    assert_eq!(end_empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(end_empty.error(), "empty_idempotency_key");
    assert!(end_empty.json()["message"].is_null());

    let ended = desk
        .post(
            &format!("/api/payment-plans/{plan_id}/end"),
            json!({ "idempotency_key": "pp-end", "reason": "Paid off early" }),
        )
        .await;
    assert_eq!(ended.status, StatusCode::OK);
    assert_eq!(ended.json(), json!({ "payment_plan_id": plan_id }));

    let after_end = desk
        .get(&format!("/api/patients/{patient_id}/ledger"))
        .await;
    assert_eq!(after_end.json()["payment_plan"], Value::Null);

    let ended_again = desk
        .post(
            &format!("/api/payment-plans/{plan_id}/end"),
            json!({ "idempotency_key": "pp-end-again", "reason": "Paid off early" }),
        )
        .await;
    assert_eq!(ended_again.status, StatusCode::CONFLICT);
    assert_eq!(ended_again.error(), "plan_already_ended");
    assert_eq!(
        ended_again.message(),
        "This payment plan has already ended."
    );
}

const OWED_AFTER_CREDIT_FIRST: i64 = 192_500;

impl Desk {
    async fn apply_credit(&self, patient_id: &str, key: &str) -> Reply {
        self.post(
            &format!("/api/patients/{patient_id}/credit/apply"),
            json!({ "idempotency_key": key }),
        )
        .await
    }

    async fn credit_before_the_charges(&self, patient_id: &str) {
        let total = fee_total(&self.ledger(patient_id).await);
        assert_eq!(total, OWED_AFTER_CREDIT_FIRST);
        self.pay(patient_id, "credit-first", "cash", total + 5_000)
            .await;
        self.charge_all(patient_id, "charges").await;
    }
}

#[tokio::test]
async fn applying_credit_moves_exactly_the_offered_amount_onto_the_charges_and_replays_on_the_same_key()
 {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.credit_before_the_charges(&patient_id).await;
    let before = desk.ledger(&patient_id).await;
    assert_eq!(before["credit_cents"], OWED_AFTER_CREDIT_FIRST + 5_000);
    assert_eq!(before["patient_due_cents"], OWED_AFTER_CREDIT_FIRST);
    assert_eq!(before["applicable_credit_cents"], OWED_AFTER_CREDIT_FIRST);
    let applied = desk.apply_credit(&patient_id, "apply").await;
    assert_eq!(applied.status, StatusCode::OK);
    assert_eq!(
        applied.json(),
        json!({ "applied_cents": OWED_AFTER_CREDIT_FIRST })
    );
    let after = desk.ledger(&patient_id).await;
    assert_eq!(after["credit_cents"], 5_000);
    assert_eq!(after["patient_due_cents"], 0);
    assert_eq!(after["applicable_credit_cents"], 0);
    let replay = desk.apply_credit(&patient_id, "apply").await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(
        replay.json(),
        json!({ "applied_cents": OWED_AFTER_CREDIT_FIRST })
    );
    assert_eq!(desk.ledger(&patient_id).await["credit_cents"], 5_000);
    assert_eq!(
        desk.count(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'apply_patient_credit' \
             AND outcome = 'success'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn family_statement_route_combines_guarantor_and_children_supports_through_and_rejects_bad_queries()
 {
    let desk = desk().await;
    let patient_id = desk.patient(UNCHARGED_CHART_NUMBER).await;
    desk.charge_all(&patient_id, "fam-parent-charge").await;
    let parent_ledger = desk.ledger(&patient_id).await;
    let parent_due = parent_ledger["patient_due_cents"].as_i64().unwrap();
    let guarantor_person_id = parent_ledger["responsible_person_id"]
        .as_str()
        .unwrap()
        .to_string();

    let office_id: String = desk.get("/api/offices").await.json().as_array().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let child = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "fam-child-register",
                "home_office_id": office_id,
                "person": {
                    "first_name": "Kira",
                    "last_name": "StatementKid",
                    "birth_date": "2017-04-10"
                },
                "responsible_person_id": guarantor_person_id,
            }),
        )
        .await;
    assert_eq!(child.status, StatusCode::CREATED);
    let child_patient_id = child.json()["patient_id"].as_str().unwrap().to_string();

    let from_parent = desk
        .get(&format!("/api/patients/{patient_id}/family-statement"))
        .await;
    assert_eq!(from_parent.status, StatusCode::OK);
    let body = from_parent.json();
    assert_eq!(body["guarantor_person_id"], guarantor_person_id);
    assert_eq!(body["members"].as_array().unwrap().len(), 2);
    assert_eq!(body["total_patient_due_cents"], parent_due);
    assert_eq!(body["total_balance_cents"], parent_ledger["balance_cents"]);
    assert!(!body["rows"].as_array().unwrap().is_empty());

    let from_child = desk
        .get(&format!(
            "/api/patients/{child_patient_id}/family-statement"
        ))
        .await;
    assert_eq!(from_child.status, StatusCode::OK);
    assert_eq!(from_child.json(), body);

    let historical = desk
        .get(&format!(
            "/api/patients/{patient_id}/family-statement?through=2020-01-01"
        ))
        .await;
    assert_eq!(historical.status, StatusCode::OK);
    assert_eq!(historical.json()["as_of"], "2020-01-01");
    assert_eq!(historical.json()["total_balance_cents"], 0);
    assert_eq!(historical.json()["rows"], json!([]));

    let bad_date = desk
        .get(&format!(
            "/api/patients/{patient_id}/family-statement?through=not-a-date"
        ))
        .await;
    assert_eq!(bad_date.status, StatusCode::BAD_REQUEST);

    let unknown_param = desk
        .get(&format!(
            "/api/patients/{patient_id}/family-statement?extra=1"
        ))
        .await;
    assert_eq!(unknown_param.status, StatusCode::BAD_REQUEST);
}
