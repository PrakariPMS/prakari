use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::http::StatusCode;
use prakari::demo::{
    DEMO_BILLING_USER_ID, DEMO_MANAGER_USER_ID, DEMO_ROLE_USERS, DEMO_STOCK_FRONT_DESK_USER_ID,
    EVERY_WEEKDAY,
};
use serde_json::{Value, json};

use crate::common::{Reply, send_get, send_post_json, sign_in};

async fn get_json(app: &Router, cookie: &str, uri: &str) -> Reply {
    send_get(app, uri, Some(cookie)).await
}

async fn post_json(app: &Router, cookie: &str, uri: &str, body: Value) -> Reply {
    send_post_json(app, uri, Some(cookie), body).await
}

fn demo_app() -> Router {
    let store = startup::demo_store_sharing(None, &EVERY_WEEKDAY).unwrap();
    router(AppState::new(store, Mode::Demo), None)
}

fn dentist_user_id() -> &'static str {
    DEMO_ROLE_USERS
        .iter()
        .find(|user| user.template == "dds")
        .unwrap()
        .user_id
}

async fn marisol_ids(app: &Router, cookie: &str) -> (String, String) {
    let reply = get_json(app, cookie, "/api/people?q=Marisol").await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let hit = &body.as_array().unwrap()[0];
    (
        hit["patient_id"].as_str().unwrap().to_string(),
        hit["chart_id"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn acknowledge_history_records_and_exposes_acknowledgments_and_refuses_blank_signer_or_future_date()
 {
    let app = demo_app();
    let dds = sign_in(&app, dentist_user_id()).await;
    let fd = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let (_patient_id, chart_id) = marisol_ids(&app, &dds).await;

    let denied = post_json(
        &app,
        &fd,
        &format!("/api/charts/{chart_id}/commands"),
        json!({
            "idempotency_key": "ack-fd-denied",
            "commands": [{ "command": "acknowledge_history", "signer_name": "Marisol Vega" }]
        }),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let blank = post_json(
        &app,
        &dds,
        &format!("/api/charts/{chart_id}/commands"),
        json!({
            "idempotency_key": "ack-blank",
            "commands": [{ "command": "acknowledge_history", "signer_name": "   " }]
        }),
    )
    .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(blank.json()["error"], "acknowledgment_signer_required");
    assert_eq!(
        blank.json()["message"],
        "Enter the name of the person who signed."
    );

    let future = post_json(
        &app,
        &dds,
        &format!("/api/charts/{chart_id}/commands"),
        json!({
            "idempotency_key": "ack-future",
            "commands": [{
                "command": "acknowledge_history",
                "signer_name": "Marisol Vega",
                "signed_on": "2099-01-01"
            }]
        }),
    )
    .await;
    assert_eq!(future.status, StatusCode::CONFLICT);
    assert_eq!(future.json()["error"], "acknowledgment_date_in_future");
    assert_eq!(
        future.json()["message"],
        "The acknowledgment date cannot be in the future."
    );

    let recorded = post_json(
        &app,
        &dds,
        &format!("/api/charts/{chart_id}/commands"),
        json!({
            "idempotency_key": "ack-ok",
            "commands": [{
                "command": "acknowledge_history",
                "signer_name": "Marisol Vega",
                "note": "Signed after penicillin update"
            }]
        }),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK);
    assert_eq!(recorded.json()["undoable"], false);

    let history_reply = get_json(&app, &dds, &format!("/api/charts/{chart_id}/history")).await;
    assert_eq!(history_reply.status, StatusCode::OK);
    let body = history_reply.json();
    let acks = body["acknowledgments"].as_array().unwrap();
    assert_eq!(acks.len(), 1);
    assert_eq!(acks[0]["signer_name"], "Marisol Vega");
    assert_eq!(acks[0]["note"], "Signed after penicillin update");
    assert_eq!(acks[0]["at_visit"], false);
    assert!(acks[0].get("appointment_id").is_none());
    assert!(acks[0]["signed_on"].as_str().is_some());
    assert!(acks[0]["acknowledged_at"].as_str().is_some());
    assert!(acks[0]["recorded_by_name"].as_str().is_some());
}

#[tokio::test]
async fn record_bundle_route_allows_office_manager_requires_reason_and_denies_unauthorized_roles_without_existence_leaks()
 {
    let app = demo_app();
    let om = sign_in(&app, DEMO_MANAGER_USER_ID).await;
    let dds = sign_in(&app, dentist_user_id()).await;
    let fd = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let bil = sign_in(&app, DEMO_BILLING_USER_ID).await;
    let (patient_id, _chart_id) = marisol_ids(&app, &om).await;

    for cookie in [&dds, &fd, &bil] {
        let on_real = get_json(
            &app,
            cookie,
            &format!("/api/patients/{patient_id}/record-bundle?reason=Dispute"),
        )
        .await;
        let on_missing = get_json(
            &app,
            cookie,
            "/api/patients/01JA00000000000000000009ZZ/record-bundle?reason=Dispute",
        )
        .await;
        assert_eq!(on_real.status, StatusCode::FORBIDDEN);
        assert_eq!(on_missing.status, StatusCode::FORBIDDEN);
    }

    let missing_reason = get_json(
        &app,
        &om,
        &format!("/api/patients/{patient_id}/record-bundle"),
    )
    .await;
    assert_eq!(missing_reason.status, StatusCode::CONFLICT);
    assert_eq!(missing_reason.json()["error"], "blank_reason");
    assert_eq!(
        missing_reason.json()["message"],
        "Enter a reason for pulling this record bundle."
    );

    let stray_param = get_json(
        &app,
        &om,
        &format!("/api/patients/{patient_id}/record-bundle?reason=Audit&bogus=1"),
    )
    .await;
    assert_eq!(stray_param.status, StatusCode::BAD_REQUEST);

    let pulled = get_json(
        &app,
        &om,
        &format!("/api/patients/{patient_id}/record-bundle?reason=Patient+billing+dispute"),
    )
    .await;
    assert_eq!(pulled.status, StatusCode::OK);
    let body = pulled.json();
    assert_eq!(body["patient_id"], patient_id);
    assert_eq!(body["patient_name"], "Marisol Vega");
    assert_eq!(body["reason"], "Patient billing dispute");
    assert!(!body["procedures"].as_array().unwrap().is_empty());
    assert!(!body["notes"].as_array().unwrap().is_empty());
    assert!(!body["claims"].as_array().unwrap().is_empty());
    assert!(
        body["audit_trail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["action"] == "pull_record_bundle"
                && row["reason"] == "Patient billing dispute")
    );
}
