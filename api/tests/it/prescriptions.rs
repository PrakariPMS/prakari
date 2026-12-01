use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_ROLE_USERS, EVERY_WEEKDAY};
use serde_json::{Value, json};
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    set_cookie: Option<String>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn cookie(&self) -> String {
        self.set_cookie
            .as_deref()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        body,
        set_cookie,
    }
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.cookie()
}

fn demo_user(template: &str) -> &'static str {
    DEMO_ROLE_USERS
        .iter()
        .find(|user| user.template == template)
        .unwrap()
        .user_id
}

async fn get(app: &Router, path: &str, cookie: &str) -> Reply {
    send(
        app,
        Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn post_json(app: &Router, path: &str, cookie: &str, body: Value) -> Reply {
    send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn chart_for_name(app: &Router, cookie: &str, query: &str) -> (String, String) {
    let reply = get(app, &format!("/api/people?q={query}"), cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let first = &body.as_array().unwrap()[0];
    (
        first["chart_id"].as_str().unwrap().to_string(),
        first["patient_id"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn allergy_conflict_blocks_until_overridden_with_reason_and_names_allergy_and_reaction() {
    let store = startup::demo_store_sharing(None, &EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let dentist = sign_in(&app, demo_user("dds")).await;
    let (chart_id, _) = chart_for_name(&app, &dentist, "Owen").await;

    let add_allergy = post_json(
        &app,
        &format!("/api/charts/{chart_id}/commands"),
        &dentist,
        json!({
            "idempotency_key": "allergy-owen-pen",
            "commands": [{
                "command": "record_history",
                "kind": "allergy",
                "name": "Penicillin",
                "detail": "Anaphylaxis",
            }],
        }),
    )
    .await;
    assert_eq!(add_allergy.status, StatusCode::OK);

    let check = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions/check"),
        &dentist,
        json!({ "drug_name": "Amoxicillin" }),
    )
    .await;
    assert_eq!(check.status, StatusCode::OK);
    let check_json = check.json();
    assert_eq!(check_json["requires_allergy_override"], json!(true));
    assert_eq!(
        check_json["allergy_alerts"][0]["allergen"],
        json!("Penicillin")
    );
    assert_eq!(
        check_json["allergy_alerts"][0]["reaction"],
        json!("Anaphylaxis")
    );
    assert!(
        check_json["allergy_alerts"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Penicillin")
    );
    assert!(
        check_json["allergy_alerts"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Anaphylaxis")
    );

    let blocked = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions"),
        &dentist,
        json!({
            "idempotency_key": "rx-owen-blocked",
            "drug_name": "Amoxicillin",
            "strength": "500 mg",
            "directions": "Take 1 capsule three times daily for 7 days",
            "quantity": "21 capsules",
            "refills": 0,
        }),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::CONFLICT);
    let blocked_json = blocked.json();
    assert_eq!(blocked_json["error"], json!("allergy_conflict"));
    assert!(
        blocked_json["message"]
            .as_str()
            .unwrap()
            .contains("Penicillin")
    );
    assert!(
        blocked_json["message"]
            .as_str()
            .unwrap()
            .contains("Anaphylaxis")
    );
    assert_eq!(blocked_json["alerts"][0]["allergen"], json!("Penicillin"));
    assert_eq!(blocked_json["alerts"][0]["reaction"], json!("Anaphylaxis"));

    let overridden = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions"),
        &dentist,
        json!({
            "idempotency_key": "rx-owen-override",
            "drug_name": "Amoxicillin",
            "strength": "500 mg",
            "directions": "Take 1 capsule three times daily for 7 days",
            "quantity": "21 capsules",
            "refills": 0,
            "allergy_override_reason": "Allergist cleared oral amoxicillin after graded challenge",
        }),
    )
    .await;
    assert_eq!(overridden.status, StatusCode::CREATED);
    let written = overridden.json();
    assert_eq!(written["allergy_override_allergen"], json!("Penicillin"));
    assert_eq!(written["allergy_override_reaction"], json!("Anaphylaxis"));
    assert_eq!(
        written["allergy_override_reason"],
        json!("Allergist cleared oral amoxicillin after graded challenge")
    );

    let listed = get(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions"),
        &dentist,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let rows = listed.json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], written["id"]);
}

#[tokio::test]
async fn pregnancy_category_d_warns_before_sign_and_refuses_unacknowledged_write() {
    let store = startup::demo_store_sharing(None, &EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let dentist = sign_in(&app, demo_user("dds")).await;
    let (chart_id, _) = chart_for_name(&app, &dentist, "Beatrix").await;

    let add_preg = post_json(
        &app,
        &format!("/api/charts/{chart_id}/commands"),
        &dentist,
        json!({
            "idempotency_key": "preg-beatrix",
            "commands": [{
                "command": "record_history",
                "kind": "risk_flag",
                "name": "pregnancy",
                "detail": "22 weeks",
            }],
        }),
    )
    .await;
    assert_eq!(add_preg.status, StatusCode::OK);

    let check = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions/check"),
        &dentist,
        json!({ "drug_name": "Doxycycline" }),
    )
    .await;
    assert_eq!(check.status, StatusCode::OK);
    let check_json = check.json();
    assert_eq!(check_json["requires_pregnancy_acknowledgment"], json!(true));
    assert_eq!(check_json["pregnancy_warning"]["category"], json!("D"));
    assert!(
        check_json["pregnancy_warning"]["message"]
            .as_str()
            .unwrap()
            .contains("Category D")
    );

    let unack = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions"),
        &dentist,
        json!({
            "idempotency_key": "rx-doxy-unack",
            "drug_name": "Doxycycline",
            "strength": "100 mg",
            "directions": "Take 1 capsule twice daily for 7 days",
            "quantity": "14 capsules",
            "refills": 0,
        }),
    )
    .await;
    assert_eq!(unack.status, StatusCode::CONFLICT);
    let unack_json = unack.json();
    assert_eq!(unack_json["error"], json!("pregnancy_risk_unacknowledged"));
    assert_eq!(unack_json["warning"]["category"], json!("D"));

    let ack = post_json(
        &app,
        &format!("/api/charts/{chart_id}/prescriptions"),
        &dentist,
        json!({
            "idempotency_key": "rx-doxy-ack",
            "drug_name": "Doxycycline",
            "strength": "100 mg",
            "directions": "Take 1 capsule twice daily for 7 days",
            "quantity": "14 capsules",
            "refills": 0,
            "pregnancy_warning_acknowledged": true,
        }),
    )
    .await;
    assert_eq!(ack.status, StatusCode::CREATED);
    let written = ack.json();
    assert_eq!(written["pregnancy_category"], json!("D"));
    assert_eq!(written["pregnancy_warning_acknowledged"], json!(true));
    assert!(
        written["pregnancy_warning_text"]
            .as_str()
            .unwrap()
            .contains("Category D")
    );
}

#[tokio::test]
async fn dental_assistant_cannot_write_prescription_and_manager_reviews_prescribing_report_and_annotations()
 {
    let store = startup::demo_store_sharing(None, &EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let dentist = sign_in(&app, demo_user("dds")).await;
    let assistant = sign_in(&app, demo_user("ast")).await;
    let manager = sign_in(&app, DEMO_MANAGER_USER_ID).await;
    let (priya_chart, _) = chart_for_name(&app, &dentist, "Priya").await;

    let forbidden = post_json(
        &app,
        &format!("/api/charts/{priya_chart}/prescriptions"),
        &assistant,
        json!({
            "idempotency_key": "ast-rx",
            "drug_name": "Amoxicillin",
            "strength": "500 mg",
            "directions": "Take 1 capsule three times daily for 7 days",
            "quantity": "21 capsules",
            "refills": 0,
        }),
    )
    .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    let priya_rxs = get(
        &app,
        &format!("/api/charts/{priya_chart}/prescriptions"),
        &dentist,
    )
    .await;
    assert_eq!(priya_rxs.status, StatusCode::OK);
    let rx_id = priya_rxs.json()[0]["id"].as_str().unwrap().to_string();

    let annotated = post_json(
        &app,
        &format!("/api/charts/{priya_chart}/prescriptions/{rx_id}/annotations"),
        &assistant,
        json!({
            "idempotency_key": "ann-priya-1",
            "note": "Patient confirmed pharmacy pickup",
        }),
    )
    .await;
    assert_eq!(annotated.status, StatusCode::CREATED);
    assert_eq!(
        annotated.json()["note"],
        json!("Patient confirmed pharmacy pickup")
    );

    let report = get(
        &app,
        &format!("/api/reports/prescriptions?office_id={DEMO_OFFICE_ID}"),
        &manager,
    )
    .await;
    assert_eq!(report.status, StatusCode::OK);
    let report_json = report.json();
    let row = report_json["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == json!(rx_id))
        .unwrap();
    assert_eq!(row["cells"][1], json!("Dr. Naomi Abernathy"));
    assert_eq!(row["cells"][2], json!("Priya Nandakumar"));
    assert_eq!(row["cells"][3], json!("Hydrocodone/Acetaminophen 5-325 mg"));
    assert_eq!(row["cells"][4], json!("12 tablets"));
    assert_eq!(row["cells"][5], json!("Review — Schedule II"));
    assert_eq!(
        row["cells"][7],
        json!("1: Patient confirmed pharmacy pickup")
    );
}
