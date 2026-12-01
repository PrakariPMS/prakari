use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST_USER_ID: &str = "01JD0000000000000000000012";
const ASSISTANT_USER_ID: &str = "01JD0000000000000000000018";
const OWNER_USER_ID: &str = "01JD0000000000000000000013";

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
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

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn post(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let (reply, cookie) = send(
        app,
        post("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    cookie.unwrap()
}

#[tokio::test]
async fn referral_provider_and_outgoing_referral_routes_enforce_permissions_and_full_lifecycle() {
    let store = startup::every_day_demo_store().unwrap();
    let (chart_id, dentist_provider_id) = store
        .call(|db| {
            let chart_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM chart WHERE role = 'office' ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let provider_id: String = db
                .conn()
                .query_row("SELECT id FROM provider ORDER BY id LIMIT 1", [], |row| {
                    row.get(0)
                })
                .unwrap();
            (chart_id, provider_id)
        })
        .await
        .unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);

    let owner = sign_in(&app, OWNER_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let assistant = sign_in(&app, ASSISTANT_USER_ID).await;
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let (listed, _) = send(&app, get("/api/referral-providers", Some(&dentist))).await;
    assert_eq!(listed.status, StatusCode::OK);
    let providers = listed.json();
    let arr = providers.as_array().unwrap();
    assert!(arr.iter().any(|row| row["name"] == "Dr. Nadia Okafor"));
    assert!(arr.iter().any(|row| row["name"] == "Dr. Samuel Reyes"));

    let (denied_setup, _) = send(
        &app,
        post(
            "/api/referral-providers",
            Some(&dentist),
            json!({
                "idempotency_key": "deny-setup-rp",
                "name": "Dr. New Perio",
                "specialty": "Periodontics",
                "direction": "outgoing",
            }),
        ),
    )
    .await;
    assert_eq!(denied_setup.status, StatusCode::FORBIDDEN);

    let (created_rp, _) = send(
        &app,
        post(
            "/api/referral-providers",
            Some(&owner),
            json!({
                "idempotency_key": "create-rp-1",
                "name": "Dr. Priya Patel",
                "specialty": "Endodontics",
                "practice_name": "Mile High Endo",
                "phone": "303-555-0199",
                "direction": "outgoing",
            }),
        ),
    )
    .await;
    assert_eq!(created_rp.status, StatusCode::OK);
    let recipient_id = created_rp.json()["id"].as_str().unwrap().to_string();

    let (denied_create, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/referrals"),
            Some(&front_desk),
            json!({
                "idempotency_key": "deny-create-ref",
                "recipient_provider_id": &recipient_id,
                "referring_provider_id": &dentist_provider_id,
                "tooth": "19",
                "reason": "Root canal",
                "urgency": "urgent",
            }),
        ),
    )
    .await;
    assert_eq!(denied_create.status, StatusCode::FORBIDDEN);

    let (created_ref, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/referrals"),
            Some(&dentist),
            json!({
                "idempotency_key": "create-ref-api-1",
                "recipient_provider_id": &recipient_id,
                "referring_provider_id": &dentist_provider_id,
                "tooth": "19",
                "reason": "Endodontic therapy #19",
                "urgency": "urgent",
                "sent_on": "2026-08-01",
                "attach_active_coverage": true,
            }),
        ),
    )
    .await;
    assert_eq!(created_ref.status, StatusCode::CREATED);
    let referral_id = created_ref.json()["id"].as_str().unwrap().to_string();

    let (sched_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/referrals/{referral_id}/status"),
            Some(&assistant),
            json!({
                "idempotency_key": "sched-ref-api-1",
                "status": "scheduled",
                "scheduled_on": "2026-08-10",
            }),
        ),
    )
    .await;
    assert_eq!(sched_reply.status, StatusCode::OK);
    assert_eq!(sched_reply.json()["status"], "scheduled");

    let (worklist, _) = send(&app, get("/api/reports/referrals", Some(&dentist))).await;
    assert_eq!(worklist.status, StatusCode::OK);
    let rows = worklist.json()["rows"].as_array().unwrap().clone();
    assert!(rows.iter().any(|row| row["key"] == referral_id));

    let (report_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/referrals/{referral_id}/report"),
            Some(&dentist),
            json!({
                "idempotency_key": "complete-ref-api-1",
                "completed_on": "2026-08-15",
                "report_summary": "Root canal completed on #19.",
            }),
        ),
    )
    .await;
    assert_eq!(report_reply.status, StatusCode::OK);
    assert_eq!(report_reply.json()["status"], "completed");

    let (after_complete, _) = send(&app, get("/api/reports/referrals", Some(&dentist))).await;
    assert_eq!(after_complete.status, StatusCode::OK);
    assert!(
        !after_complete.json()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == referral_id)
    );
}

#[tokio::test]
async fn incoming_referral_registration_and_consult_report_routes_work_end_to_end() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);

    let manager = sign_in(&app, DEMO_MANAGER_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let (providers_reply, _) = send(&app, get("/api/referral-providers", Some(&manager))).await;
    assert_eq!(providers_reply.status, StatusCode::OK);
    let referring = providers_reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Dr. Samuel Reyes")
        .unwrap()
        .clone();
    let referring_id = referring["id"].as_str().unwrap().to_string();
    let source_id = referring["referral_source_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (registered, _) = send(
        &app,
        post(
            "/api/patients",
            Some(&front_desk),
            json!({
                "idempotency_key": "reg-incoming-api-1",
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Clara",
                    "last_name": "Vance",
                    "birth_date": "1983-06-21",
                    "mobile_phone": "3035550188",
                },
                "referring_provider_id": &referring_id,
                "incoming_referral_reason": "Implant consultation",
            }),
        ),
    )
    .await;
    assert_eq!(registered.status, StatusCode::CREATED);
    let patient_id = registered.json()["patient_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (reg_view, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/registration"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(reg_view.status, StatusCode::OK);
    let body = reg_view.json();
    assert_eq!(body["referral"]["source_id"], source_id);
    assert_eq!(
        body["referral"]["source"],
        "Dr. Samuel Reyes (General Dentistry)"
    );
    let incoming_id = body["incoming_referrals"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (denied_consult, _) = send(
        &app,
        post(
            &format!("/api/patients/{patient_id}/incoming-referrals/{incoming_id}/consult-report"),
            Some(&front_desk),
            json!({
                "idempotency_key": "deny-consult",
                "summary": "Not allowed",
            }),
        ),
    )
    .await;
    assert_eq!(denied_consult.status, StatusCode::FORBIDDEN);

    let (sent_consult, _) = send(
        &app,
        post(
            &format!("/api/patients/{patient_id}/incoming-referrals/{incoming_id}/consult-report"),
            Some(&dentist),
            json!({
                "idempotency_key": "send-consult-api-1",
                "summary": "Implant site evaluated; ready for fixture placement.",
            }),
        ),
    )
    .await;
    assert_eq!(sent_consult.status, StatusCode::OK);
    assert!(sent_consult.json()["sent_on"].as_str().is_some());

    let (listed_incoming, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/incoming-referrals"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(listed_incoming.status, StatusCode::OK);
    assert_eq!(
        listed_incoming.json()[0]["consult_report_summary"],
        "Implant site evaluated; ready for fixture placement."
    );
}
