use api::app::{AppState, Mode, router};
use api::startup;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::commands::CommandRequest;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_PRACTICE_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Option<String>, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").to_string());
    let body = to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (status, cookie, body)
}

async fn sign_in(app: &axum::Router, user_id: &str) -> String {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap();
    let (status, cookie, _) = send(app, req).await;
    assert_eq!(status, StatusCode::OK);
    cookie.expect("session cookie")
}

async fn get_req(app: &axum::Router, uri: &str, cookie: &str) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = send(app, req).await;
    (status, body)
}

#[tokio::test]
async fn multi_location_http_office_scoping_and_consolidated_payroll_reports() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (owner_id, north_office, north_coord_id, main_patient_id, north_patient_id): (
        String,
        String,
        String,
        String,
        String,
    ) = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let bldg = prakari::organization::create_building(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "ml-api-bldg",
                    request_hash: "ml-api-bldg",
                },
                &prakari::organization::NewBuilding {
                    street: "200 North Ave",
                    city: "Chicago",
                    region: "IL",
                    postal_code: "60602",
                    timezone: "America/Chicago",
                },
            )
            .unwrap();
            let north = prakari::organization::create_office(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "ml-api-office",
                    request_hash: "ml-api-office",
                },
                &prakari::organization::NewOffice {
                    practice_id: DEMO_PRACTICE_ID,
                    building_id: &bldg,
                    name: "Cedar Ridge North",
                    sales_tax_bp: 0,
                },
            )
            .unwrap();
            let main_patient: String = db
                .conn()
                .query_row(
                    "SELECT id FROM patient WHERE home_office_id = ?1 AND record_state = 'active' ORDER BY id LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let north_person = "01MLAPIPERSON0000000000001";
            let north_patient = "01MLAPIPATNT00000000000001";
            let north_chart = "01MLAPICHART00000000000001";
            db.conn()
                .execute(
                    "INSERT INTO person (id, first_name, last_name, birth_date) \
                     VALUES (?1, 'Zora', 'Halvorsen', '1992-08-19')",
                    [north_person],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO patient (id, practice_id, person_id, home_office_id, record_state) \
                     VALUES (?1, ?2, ?3, ?4, 'active')",
                    [north_patient, DEMO_PRACTICE_ID, north_person, north.as_str()],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', ?1)",
                    [north_chart, north_patient],
                )
                .unwrap();

            let coord = "01MLAPICOORD00000000000001";
            db.conn()
                .execute("INSERT INTO user (id, name) VALUES (?1, 'North Coordinator')", [coord])
                .unwrap();
            db.conn()
                .execute("INSERT INTO role (id, name, assignable_by_manager) VALUES ('role-api-north', 'North Only', 1)", [])
                .unwrap();
            for perm in ["patient.view", "schedule.view"] {
                db.conn()
                    .execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES ('role-api-north', ?1)",
                        [perm],
                    )
                    .unwrap();
            }
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01MLAPIUR00000000000000001', ?1, 'role-api-north', ?2, '2020-01-01')",
                    [coord, north.as_str()],
                )
                .unwrap();
            (
                owner,
                north,
                coord.to_string(),
                main_patient,
                north_patient.to_string(),
            )
        })
        .await
        .unwrap();

    let north_cookie = sign_in(&app, &north_coord_id).await;
    let owner_cookie = sign_in(&app, &owner_id).await;

    let (search_status, search_body) =
        get_req(&app, "/api/people?q=Halvorsen", &north_cookie).await;
    assert_eq!(search_status, StatusCode::OK);
    let hits: Value = serde_json::from_slice(&search_body).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["patient_id"], north_patient_id);

    let (main_search_status, main_search_body) =
        get_req(&app, "/api/people?q=a", &north_cookie).await;
    assert_eq!(main_search_status, StatusCode::OK);
    let main_hits: Value = serde_json::from_slice(&main_search_body).unwrap();
    assert!(
        main_hits
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["patient_id"] != main_patient_id),
        "North-only user must not receive Main-only patients in /api/people"
    );

    let (north_pat_status, _) = get_req(
        &app,
        &format!("/api/patients/{north_patient_id}"),
        &north_cookie,
    )
    .await;
    assert_eq!(north_pat_status, StatusCode::OK);

    let (main_pat_status, _) = get_req(
        &app,
        &format!("/api/patients/{main_patient_id}"),
        &north_cookie,
    )
    .await;
    assert_eq!(main_pat_status, StatusCode::FORBIDDEN);

    let (prod_office_status, prod_office_body) = get_req(
        &app,
        "/api/reports/production?group_by=office",
        &owner_cookie,
    )
    .await;
    assert_eq!(prod_office_status, StatusCode::OK);
    let prod_office: Value = serde_json::from_slice(&prod_office_body).unwrap();
    assert_eq!(prod_office["name"], "production");

    let (prod_cons_status, prod_cons_body) = get_req(
        &app,
        "/api/reports/production?group_by=consolidated",
        &owner_cookie,
    )
    .await;
    assert_eq!(prod_cons_status, StatusCode::OK);
    let prod_cons: Value = serde_json::from_slice(&prod_cons_body).unwrap();
    assert_eq!(prod_cons["name"], "production");

    let (payroll_status, payroll_body) = get_req(
        &app,
        "/api/reports/provider_collections?group_by=office_provider",
        &owner_cookie,
    )
    .await;
    assert_eq!(payroll_status, StatusCode::OK);
    let payroll: Value = serde_json::from_slice(&payroll_body).unwrap();
    assert_eq!(payroll["name"], "provider_collections");

    let (csv_status, csv_body) = get_req(
        &app,
        "/api/reports/provider_collections?format=csv&group_by=office_provider",
        &owner_cookie,
    )
    .await;
    assert_eq!(csv_status, StatusCode::OK);
    let csv_text = String::from_utf8(csv_body).unwrap();
    assert!(csv_text.contains("Location,Provider,Collections,Adjustments,Refunds,Net collections"));
    let _ = north_office;
}
