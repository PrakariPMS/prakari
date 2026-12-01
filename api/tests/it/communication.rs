use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::DEMO_USER_ID;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Desk {
    app: Router,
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

async fn desk() -> Desk {
    let store: Store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let sign_in = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&json!({ "user_id": DEMO_USER_ID })).unwrap(),
        ))
        .unwrap();
    let (reply, cookie) = send(&app, sign_in).await;
    assert_eq!(reply.status, StatusCode::OK);
    Desk {
        app,
        cookie: cookie.unwrap(),
    }
}

impl Desk {
    async fn get(&self, path: &str) -> Reply {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::COOKIE, &self.cookie)
            .body(Body::empty())
            .unwrap();
        send(&self.app, request).await.0
    }

    async fn post(&self, path: &str, body: Value) -> Reply {
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        send(&self.app, request).await.0
    }
}

#[tokio::test]
async fn communication_preference_marketing_consent_and_enforcement_routes_work_end_to_end() {
    let desk = desk().await;
    let due = desk.get("/api/recall/due").await;
    assert_eq!(due.status, StatusCode::OK);
    let due_list = due.json();
    let patient_id = due_list[0]["patient_id"].as_str().unwrap().to_string();

    let bad_pref = desk
        .post(
            &format!("/api/patients/{patient_id}/communication-preference"),
            json!({
                "idempotency_key": "pref-bad",
                "preferred_channel": "text",
                "allow_voicemail": false,
                "extra": true,
            }),
        )
        .await;
    assert_eq!(bad_pref.status, StatusCode::BAD_REQUEST);

    let pref = desk
        .post(
            &format!("/api/patients/{patient_id}/communication-preference"),
            json!({
                "idempotency_key": "pref-1",
                "preferred_channel": "text",
                "allow_voicemail": false,
            }),
        )
        .await;
    assert_eq!(pref.status, StatusCode::OK);
    let pref_json = pref.json();
    assert_eq!(pref_json["preferred_channel"], "text");
    assert_eq!(pref_json["allow_voicemail"], false);
    let captured_on = pref_json["captured_on"].as_str().unwrap().to_string();
    assert_eq!(captured_on.len(), 10);

    let bad_opt = desk
        .post(
            &format!("/api/patients/{patient_id}/marketing-consent"),
            json!({
                "idempotency_key": "",
                "opted_out": true,
            }),
        )
        .await;
    assert_eq!(bad_opt.status, StatusCode::BAD_REQUEST);

    let opt = desk
        .post(
            &format!("/api/patients/{patient_id}/marketing-consent"),
            json!({
                "idempotency_key": "opt-1",
                "opted_out": true,
            }),
        )
        .await;
    assert_eq!(opt.status, StatusCode::OK);
    let opt_json = opt.json();
    assert_eq!(opt_json["opted_out"], true);
    let occurred_at = opt_json["occurred_at"].as_str().unwrap().to_string();
    assert!(occurred_at.ends_with('Z'), "{occurred_at}");

    let reg = desk
        .get(&format!("/api/patients/{patient_id}/registration"))
        .await;
    assert_eq!(reg.status, StatusCode::OK);
    let reg_json = reg.json();
    assert_eq!(
        reg_json["communication_preference"],
        json!({
            "preferred_channel": "text",
            "allow_voicemail": false,
            "captured_on": captured_on,
        })
    );
    assert_eq!(
        reg_json["marketing_consent"],
        json!({
            "opted_out": true,
            "occurred_at": occurred_at,
        })
    );

    for channel in ["text", "phone", "email", "mail"] {
        let send_reply = desk
            .post(
                &format!("/api/patients/{patient_id}/marketing-messages"),
                json!({
                    "idempotency_key": format!("send-{channel}"),
                    "channel": channel,
                }),
            )
            .await;
        assert_eq!(send_reply.status, StatusCode::CONFLICT, "{channel}");
        let body = send_reply.json();
        assert_eq!(body["error"], "marketing_opted_out");
        assert_eq!(
            body["message"],
            format!("This patient opted out of marketing messages on {captured_on}.")
        );
    }

    for query in [
        "/api/outreach/campaign-recipients",
        "/api/outreach/campaign-recipients?channel=text",
        "/api/outreach/campaign-recipients?channel=email",
    ] {
        let recipients = desk.get(query).await;
        assert_eq!(recipients.status, StatusCode::OK, "{query}");
        let list = recipients.json();
        assert!(
            !list
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["patient_id"] == patient_id),
            "{query}"
        );
    }

    let bad_query = desk.get("/api/outreach/campaign-recipients?extra=1").await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    let campaign_report = desk
        .get("/api/reports/recall_outreach?group_by=campaign")
        .await;
    assert_eq!(campaign_report.status, StatusCode::OK);
    assert!(
        !campaign_report.json()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == patient_id)
    );

    let opt_in = desk
        .post(
            &format!("/api/patients/{patient_id}/marketing-consent"),
            json!({
                "idempotency_key": "opt-2",
                "opted_out": false,
            }),
        )
        .await;
    assert_eq!(opt_in.status, StatusCode::OK);
    let wrong_channel = desk
        .post(
            &format!("/api/patients/{patient_id}/marketing-messages"),
            json!({
                "idempotency_key": "send-email-after-opt-in",
                "channel": "email",
            }),
        )
        .await;
    assert_eq!(wrong_channel.status, StatusCode::CONFLICT);
    assert_eq!(wrong_channel.json()["error"], "channel_not_permitted");
    assert_eq!(
        wrong_channel.json()["message"],
        "This patient requested text only."
    );
    let ok_send = desk
        .post(
            &format!("/api/patients/{patient_id}/marketing-messages"),
            json!({
                "idempotency_key": "send-text-after-opt-in",
                "channel": "text",
            }),
        )
        .await;
    assert_eq!(ok_send.status, StatusCode::OK);
    assert_eq!(ok_send.json()["channel"], "text");
}
