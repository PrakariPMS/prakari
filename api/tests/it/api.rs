use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::commands::{CommandRequest, Reader};
use prakari::dates::date_text;
use prakari::day_book;
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::demo::{
    DEMO_BILLING_USER_ID, DEMO_BUILDING_ID, DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_PRACTICE_ID,
    DEMO_USER_ID,
};
use prakari::local_time::{self, LocalRange};
use prakari::plans::{self, PlanTarget, PlanVersion};
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{
    Reply, delete, get, post_json, send, sign_in as sign_in_user, sign_in_request,
};
const MIN_APPOINTMENTS_TODAY: usize = 12;
const MIN_TOKEN_LENGTH: usize = 32;
const UNKNOWN_USER: &str = "01JD0000000000000000009999";
const UNKNOWN_OFFICE: &str = "01JD0000000000000000009998";
const TECHNICIAN: &str = "01JD0000000000000000009997";

fn post(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn delete_session(cookie: &str) -> Request<Body> {
    delete("/api/session", Some(cookie))
}

fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

async fn today(store: &Store) -> String {
    store
        .call(|db| date_text(local_time::local_today(db, DEMO_OFFICE_ID).unwrap()))
        .await
        .unwrap()
}

async fn signed_in_demo_app() -> (Router, Store, String) {
    let (app, store) = demo_app();
    let reply = send(&app, sign_in_request(DEMO_USER_ID)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let cookie = reply.session_pair();
    (app, store, cookie)
}

async fn signed_in_manager_app() -> (Router, Store, String, crate::common::TempDir) {
    let share = crate::common::unique_temp_dir("manager_app_share");
    let store = startup::demo_store_sharing(Some(&*share), &prakari::demo::EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let reply = send(&app, sign_in_request(DEMO_MANAGER_USER_ID)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let cookie = reply.session_pair();
    (app, store, cookie, share)
}

fn day_book_path(date: &str) -> String {
    format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={date}")
}

fn demo_users_json() -> Value {
    json!([
        {"user_id": "01JD0000000000000000000016", "user_name": "Stock Front Desk", "role_name": "Front desk", "purpose": "Books and checks in visits and takes payments."},
        {"user_id": "01JD0000000000000000000012", "user_name": "Dr. Naomi Abernathy", "role_name": "Dentist", "purpose": "Charts, plans treatment, signs notes and corrects any chart entry."},
        {"user_id": "01JD0000000000000000000017", "user_name": "Hannah Brooks, RDH", "role_name": "Hygienist", "purpose": "Books, charts, records perio and signs notes."},
        {"user_id": "01JD0000000000000000000018", "user_name": "Luis Ortega, RDH", "role_name": "Expanded-function hygienist or EFDA", "purpose": "Charts and signs notes. Does not book."},
        {"user_id": "01JD0000000000000000000019", "user_name": "Dental Assistant", "role_name": "Dental assistant", "purpose": "Charts and writes notes for the dentist to sign."},
        {"user_id": "01JD0000000000000000000014", "user_name": "Billing", "role_name": "Billing", "purpose": "Claims, insurance payments and the ledger. Sees the schedule, cannot book."},
        {"user_id": "01JD0000000000000000000020", "user_name": "Treatment Coordinator", "role_name": "Treatment coordinator", "purpose": "Reads the chart, writes treatment plans and books."},
        {"user_id": "01JD0000000000000000000015", "user_name": "Office Manager", "role_name": "Office manager", "purpose": "Deposits, reversals, closing the books, reports and users."},
        {"user_id": "01JD0000000000000000000013", "user_name": "Owner", "role_name": "Owner", "purpose": "Setup, users, audit and reports, plus read access to schedule, chart and notes."},
        {"user_id": "01JD0000000000000000000021", "user_name": "Outside Accountant", "role_name": "Outside accountant", "purpose": "Reads the ledger and reports. No schedule or chart."},
        {"user_id": "01JD0000000000000000000022", "user_name": "Technical Support", "role_name": "Technical support", "purpose": "Office setup only. Sees no patient and has no screen yet."},
    ])
}

#[tokio::test]
async fn mode_tells_an_unauthenticated_ui_which_sign_in_form_to_show() {
    let (demo, _store) = demo_app();
    let reply = send(&demo, get("/api/mode", None)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({ "mode": "demo", "demo_users": demo_users_json() })
    );
    let store = startup::every_day_demo_store().unwrap();
    let database = router(AppState::new(store, Mode::Database), None);
    let reply = send(&database, get("/api/mode", None)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({ "mode": "database", "demo_users": [] })
    );
}

#[tokio::test]
async fn mode_with_a_query_string_is_refused_in_both_modes() {
    let (demo, store) = demo_app();
    let database = router(AppState::new(store, Mode::Database), None);
    for app in [&demo, &database] {
        let reply = send(app, get("/api/mode?x=1", None)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
}

const IMPLICATIONS: [(&str, &str); 5] = [
    ("chart.view", "chart.view_summary"),
    ("chart.correct_any", "chart.correct_own"),
    ("money.reverse_any", "money.reverse_own"),
    ("report.production", "report.own_production"),
    ("setup.office", "schedule.hours_own"),
];

fn expected_held(template: &prakari::permissions::RoleTemplate) -> Vec<String> {
    let stock: Vec<&str> = template
        .permissions
        .iter()
        .map(|permission| permission.as_str())
        .collect();
    let mut held: BTreeSet<String> = stock.iter().map(|name| name.to_string()).collect();
    for (implier, implied) in IMPLICATIONS {
        if stock.contains(&implier) {
            held.insert(implied.to_string());
        }
    }
    held.into_iter().collect()
}

fn literal(names: &[&str]) -> Vec<String> {
    let mut sorted: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    sorted.sort();
    sorted
}

#[tokio::test]
async fn every_listed_demo_user_signs_in_and_holds_its_template_plus_the_implications() {
    let (app, _store) = demo_app();
    let listed = demo_users_json();
    for row in listed.as_array().unwrap() {
        let user_id = row["user_id"].as_str().unwrap();
        let name = row["role_name"].as_str().unwrap();
        let template = prakari::permissions::ROLE_TEMPLATES
            .iter()
            .find(|template| template.name == name)
            .unwrap();
        let signed_in = send(&app, sign_in_request(user_id)).await;
        assert_eq!(signed_in.status, StatusCode::OK, "{name}");
        let reply = send(
            &app,
            get(
                &format!("/api/permissions?office_id={DEMO_OFFICE_ID}"),
                Some(&signed_in.session_pair()),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{name}");
        let held: Vec<String> = reply.json()["held"]
            .as_array()
            .unwrap()
            .iter()
            .map(|permission| permission.as_str().unwrap().to_string())
            .collect();
        assert_eq!(held, expected_held(template), "{name}");
        match template.key {
            "own" => assert_eq!(
                held,
                literal(&[
                    "patient.view",
                    "patient.merge",
                    "schedule.view",
                    "chart.view_summary",
                    "chart.view",
                    "note.view",
                    "money.view_ledger",
                    "money.close_period",
                    "claim.view",
                    "report.production",
                    "report.financial",
                    "setup.office",
                    "setup.catalog",
                    "setup.fees",
                    "users.manage",
                    "security.admin",
                    "security.audit_view",
                    "phi.view_identifiers",
                    "phi.export",
                    "import.run",
                    "breakglass.review",
                    "report.own_production",
                    "schedule.hours_own",
                ])
            ),
            "fd" => assert_eq!(
                held,
                literal(&[
                    "patient.view",
                    "patient.edit",
                    "schedule.view",
                    "schedule.book",
                    "schedule.flow",
                    "chart.view_summary",
                    "money.view_ledger",
                    "money.charge",
                    "money.receive",
                    "money.adjust",
                    "money.reverse_own",
                    "claim.view",
                    "phi.view_identifiers",
                    "breakglass.use",
                ])
            ),
            "it" => assert_eq!(held, literal(&["setup.office", "schedule.hours_own"])),
            _ => {}
        }
    }
}

#[tokio::test]
async fn demo_sign_in_then_todays_day_book_lists_the_seeded_appointments() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    assert_eq!(book["office_id"], DEMO_OFFICE_ID);
    assert_eq!(book["date"], today);
    let appointments = book["appointments"].as_array().unwrap();
    assert!(appointments.len() >= MIN_APPOINTMENTS_TODAY);
    let served: BTreeSet<String> = appointments
        .iter()
        .map(|appointment| appointment["appointment_id"].as_str().unwrap().to_string())
        .collect();
    let stored: BTreeSet<String> = store
        .call(|db| {
            let date = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            day_book::day_book(
                db,
                &Reader {
                    user_id: DEMO_USER_ID,
                },
                DEMO_OFFICE_ID,
                date,
            )
            .unwrap()
            .appointments
            .into_iter()
            .map(|appointment| appointment.appointment_id)
            .collect()
        })
        .await
        .unwrap();
    assert_eq!(served, stored);
}

#[tokio::test]
async fn day_book_operatory_columns_carry_their_kind() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let kinds: BTreeSet<String> = book["operatories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["kind"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(kinds, BTreeSet::from(["chair".to_string()]));
}

#[tokio::test]
async fn day_book_blockouts_name_their_resource_and_times_and_no_row_id() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let blockouts = book["blockouts"].as_array().unwrap();
    assert!(!blockouts.is_empty());
    for blockout in blockouts {
        let fields: BTreeSet<&str> = blockout
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            fields,
            BTreeSet::from(["ends_local", "resource", "resource_name", "starts_local"])
        );
    }
}

#[tokio::test]
async fn day_book_appointments_are_ordered_by_start_then_operatory_then_patient() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let keys: Vec<(String, String, String)> = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|appointment| {
            (
                appointment["starts_local"].as_str().unwrap().to_string(),
                appointment["operatory_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                appointment["patient_name"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
}

#[tokio::test]
async fn day_book_without_a_session_cookie_is_unauthorized() {
    let (app, store) = demo_app();
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), None)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"], "unauthenticated");
}

#[tokio::test]
async fn offices_without_a_session_cookie_is_unauthorized() {
    let (app, _store) = demo_app();
    let reply = send(&app, get("/api/offices", None)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_unknown_session_token_is_unauthorized() {
    let (app, _store) = demo_app();
    let reply = send(&app, get("/api/offices", Some("session=not-a-real-token"))).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn signing_in_as_the_system_user_is_refused_without_a_cookie() {
    let (app, _store) = demo_app();
    let reply = send(&app, sign_in_request(SYSTEM_USER_ID)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(reply.set_cookie.is_none());
}

#[tokio::test]
async fn signing_in_as_an_unknown_user_is_refused_without_a_cookie() {
    let (app, _store) = demo_app();
    let reply = send(&app, sign_in_request(UNKNOWN_USER)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(reply.set_cookie.is_none());
}

#[tokio::test]
async fn sign_in_is_refused_when_the_server_runs_against_a_database_file() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Database), None);
    let reply = send(&app, sign_in_request(DEMO_USER_ID)).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "sign_in_disabled");
    assert!(reply.set_cookie.is_none());
}

#[tokio::test]
async fn session_cookie_is_http_only_same_site_strict_and_unguessable() {
    let (app, _store) = demo_app();
    let first = send(&app, sign_in_request(DEMO_USER_ID)).await;
    let second = send(&app, sign_in_request(DEMO_USER_ID)).await;
    let cookie = first.set_cookie.clone().unwrap();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    let token = first.session_pair();
    assert!(token.trim_start_matches("session=").len() >= MIN_TOKEN_LENGTH);
    assert_ne!(token, second.session_pair());
}

#[tokio::test]
async fn deleting_the_session_makes_the_cookie_unauthorized_again() {
    let (app, _store, cookie) = signed_in_demo_app().await;
    let signed_out = send(&app, delete_session(&cookie)).await;
    assert_eq!(signed_out.status, StatusCode::NO_CONTENT);
    assert!(signed_out.set_cookie.unwrap().contains("Max-Age=0"));
    let reply = send(&app, get("/api/offices", Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn offices_lists_the_demo_office_with_its_timezone() {
    let (app, _store, cookie) = signed_in_demo_app().await;
    let reply = send(&app, get("/api/offices", Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let offices = reply.json();
    let office = &offices.as_array().unwrap()[0];
    assert_eq!(office["id"], DEMO_OFFICE_ID);
    assert_eq!(office["timezone"], "America/Chicago");
}

#[tokio::test]
async fn day_book_with_a_malformed_date_is_a_bad_request() {
    let (app, _store, cookie) = signed_in_demo_app().await;
    let reply = send(&app, get(&day_book_path("11/05/2026"), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "invalid_date");
}

#[tokio::test]
async fn day_book_for_an_unknown_office_is_not_found() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let today = today(&store).await;
    let path = format!("/api/day-book?office_id={UNKNOWN_OFFICE}&date={today}");
    let reply = send(&app, get(&path, Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_api_paths_are_json_not_found_even_when_the_ui_is_served() {
    let ui = ui_directory("unknown-api-path");
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), Some(ui.to_path_buf()));
    let reply = send(&app, get("/api/nothing-here", None)).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
}

fn ui_directory(name: &str) -> crate::common::TempDir {
    let directory = crate::common::unique_temp_dir(name);
    std::fs::write(directory.join("index.html"), "<html>prakari ui</html>").unwrap();
    std::fs::write(directory.join("app.js"), "console.log(1)").unwrap();
    directory
}

#[tokio::test]
async fn ui_directory_is_served_with_index_html_as_the_single_page_fallback() {
    let ui = ui_directory("served-ui");
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), Some(ui.to_path_buf()));
    let root = send(&app, get("/", None)).await;
    assert_eq!(root.status, StatusCode::OK);
    assert_eq!(root.text(), "<html>prakari ui</html>");
    let asset = send(&app, get("/app.js", None)).await;
    assert_eq!(asset.text(), "console.log(1)");
    let route = send(&app, get("/schedule/2026-11-05", None)).await;
    assert_eq!(route.status, StatusCode::OK);
    assert_eq!(route.text(), "<html>prakari ui</html>");
}

#[tokio::test]
async fn static_assets_and_api_routes_set_cache_control_and_compression_headers() {
    let ui = ui_directory("cache-and-compression");
    let assets_dir = ui.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let js_body = "export const message = '".to_string() + &"a".repeat(256) + "';";
    std::fs::write(assets_dir.join("index-abc123.js"), &js_body).unwrap();
    let precompressed_gz = b"precompressed-gzip-payload-bytes";
    std::fs::write(assets_dir.join("precomp.js"), &js_body).unwrap();
    std::fs::write(assets_dir.join("precomp.js.gz"), precompressed_gz).unwrap();
    std::fs::write(assets_dir.join("font.woff2"), vec![0x77u8; 256]).unwrap();

    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), Some(ui.to_path_buf()));

    let root = app.clone().oneshot(get("/", None)).await.unwrap();
    assert_eq!(root.status(), StatusCode::OK);
    assert_eq!(
        root.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache"
    );

    let spa_route = app
        .clone()
        .oneshot(get("/schedule/2026-11-05", None))
        .await
        .unwrap();
    assert_eq!(spa_route.status(), StatusCode::OK);
    assert_eq!(
        spa_route.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache"
    );

    let asset = app
        .clone()
        .oneshot(get("/assets/index-abc123.js", None))
        .await
        .unwrap();
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(
        asset.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=31536000, immutable"
    );

    let missing_asset = app
        .clone()
        .oneshot(get("/assets/missing.js", None))
        .await
        .unwrap();
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);
    assert!(missing_asset.headers().get(header::CACHE_CONTROL).is_none());

    let api_mode = app.clone().oneshot(get("/api/mode", None)).await.unwrap();
    assert_eq!(api_mode.status(), StatusCode::OK);
    assert_eq!(
        api_mode.headers().get(header::CACHE_CONTROL).unwrap(),
        "private, no-store"
    );

    let api_404 = app
        .clone()
        .oneshot(get("/api/nothing-here", None))
        .await
        .unwrap();
    assert_eq!(api_404.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        api_404.headers().get(header::CACHE_CONTROL).unwrap(),
        "private, no-store"
    );

    let openapi_raw = app
        .clone()
        .oneshot(get("/api/v1/openapi.json", None))
        .await
        .unwrap();
    assert_eq!(openapi_raw.status(), StatusCode::OK);
    assert_eq!(
        openapi_raw.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=3600"
    );
    let raw_len = to_bytes(openapi_raw.into_body(), usize::MAX)
        .await
        .unwrap()
        .len();

    let openapi_bad_query = app
        .clone()
        .oneshot(get("/api/v1/openapi.json?unexpected=1", None))
        .await
        .unwrap();
    assert_eq!(openapi_bad_query.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        openapi_bad_query
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap(),
        "private, no-store"
    );

    for encoding in ["gzip", "br"] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/openapi.json")
            .header(header::ACCEPT_ENCODING, encoding)
            .body(Body::empty())
            .unwrap();
        let compressed = app.clone().oneshot(req).await.unwrap();
        assert_eq!(compressed.status(), StatusCode::OK);
        assert_eq!(
            compressed.headers().get(header::CONTENT_ENCODING).unwrap(),
            encoding
        );
        let compressed_len = to_bytes(compressed.into_body(), usize::MAX)
            .await
            .unwrap()
            .len();
        assert!(
            compressed_len < raw_len,
            "expected {encoding} response ({compressed_len}) to be smaller than raw ({raw_len})"
        );
    }

    let precomp_req = Request::builder()
        .method(Method::GET)
        .uri("/assets/precomp.js")
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::empty())
        .unwrap();
    let precomp = app.clone().oneshot(precomp_req).await.unwrap();
    assert_eq!(precomp.status(), StatusCode::OK);
    assert_eq!(
        precomp.headers().get(header::CONTENT_ENCODING).unwrap(),
        "gzip"
    );
    assert_eq!(
        precomp.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=31536000, immutable"
    );
    let precomp_bytes = to_bytes(precomp.into_body(), usize::MAX).await.unwrap();
    assert_eq!(precomp_bytes.as_ref(), precompressed_gz);

    let woff2_req = Request::builder()
        .method(Method::GET)
        .uri("/assets/font.woff2")
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Body::empty())
        .unwrap();
    let woff2 = app.clone().oneshot(woff2_req).await.unwrap();
    assert_eq!(woff2.status(), StatusCode::OK);
    assert!(woff2.headers().get(header::CONTENT_ENCODING).is_none());
}

#[tokio::test]
async fn without_a_ui_directory_the_root_is_not_found() {
    let (app, _store) = demo_app();
    let reply = send(&app, get("/", None)).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn concurrent_store_calls_never_overlap_and_all_complete() {
    let store = Store::spawn(Db::create_prakari_in_memory(Clock::System).unwrap());
    let active = Arc::new(AtomicUsize::new(0));
    let highest = Arc::new(AtomicUsize::new(0));
    let calls: Vec<_> = (0..16)
        .map(|_| {
            let store = store.clone();
            let active = active.clone();
            let highest = highest.clone();
            tokio::spawn(async move {
                store
                    .call(move |_db| {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        highest.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(5));
                        active.fetch_sub(1, Ordering::SeqCst);
                    })
                    .await
                    .unwrap();
            })
        })
        .collect();
    for call in calls {
        call.await.unwrap();
    }
    assert_eq!(highest.load(Ordering::SeqCst), 1);
}

#[test]
fn committed_typescript_types_are_current() {
    let committed = std::fs::read_to_string(api::types_ts::OUTPUT_PATH).unwrap_or_default();
    assert_eq!(
        committed,
        api::types_ts::render(),
        "run `cargo run -p api --bin export-types` and commit ui/src/lib/api/types.ts"
    );
}

#[tokio::test]
async fn day_book_for_a_signed_in_user_without_schedule_view_is_forbidden() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
                    [TECHNICIAN],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cookie = send(&app, sign_in_request(TECHNICIAN)).await.session_pair();
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
}

async fn scheduled_today(store: &Store) -> String {
    store
        .call(|db| {
            let date = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            day_book::day_book(
                db,
                &Reader {
                    user_id: DEMO_USER_ID,
                },
                DEMO_OFFICE_ID,
                date,
            )
            .unwrap()
            .appointments
            .into_iter()
            .find(|card| card.status == "scheduled" && card.flow.is_none())
            .unwrap()
            .appointment_id
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn arrive_seat_and_check_out_return_the_appended_event_and_the_day_book_flow() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let steps = ["arrive", "seat", "check-out"];
    let mut event_ids = Vec::new();
    for step in steps {
        let reply = send(
            &app,
            post(
                &format!("/api/appointments/{appointment_id}/{step}"),
                Some(&cookie),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{step}");
        event_ids.push(reply.json()["event_id"].as_str().unwrap().to_string());
    }
    let stored: Vec<String> = store
        .call({
            let appointment_id = appointment_id.clone();
            move |db| {
                let mut statement = db
                    .conn()
                    .prepare(
                        "SELECT id FROM appointment_event \
                         WHERE appointment_id = ?1 AND type IN ('arrived', 'seated', 'checked out') \
                         ORDER BY position",
                    )
                    .unwrap();
                statement
                    .query_map([&appointment_id], |row| row.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            }
        })
        .await
        .unwrap();
    assert_eq!(event_ids, stored);
    let repeated = send(
        &app,
        post(
            &format!("/api/appointments/{appointment_id}/arrive"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(repeated.status, StatusCode::CONFLICT);
    assert_eq!(repeated.json()["error"], "flow_out_of_order");
    assert_eq!(repeated.json()["message"], "That step is out of order.");
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appointment_id)
        .unwrap();
    assert_eq!(card["flow"], "checked_out");
    assert!(card["arrived_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(card["status"], "completed");
    assert_eq!(
        card["allowed_actions"],
        json!(["confirm", "left_message", "unconfirm"])
    );
    assert_eq!(card["undo"]["event_id"], event_ids[2]);
}

#[tokio::test]
async fn arrive_seat_and_check_out_without_schedule_flow_are_forbidden() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
                    [TECHNICIAN],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let appointment_id = scheduled_today(&store).await;
    let cookie = send(&app, sign_in_request(TECHNICIAN)).await.session_pair();
    for step in ["arrive", "seat", "check-out"] {
        let reply = send(
            &app,
            post(
                &format!("/api/appointments/{appointment_id}/{step}"),
                Some(&cookie),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{step}");
        assert_eq!(reply.json()["error"], "forbidden");
    }
}

async fn open_visits(store: &Store, count: usize) -> Vec<String> {
    let found = store
        .call(move |db| {
            let date = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            day_book::day_book(
                db,
                &Reader {
                    user_id: DEMO_USER_ID,
                },
                DEMO_OFFICE_ID,
                date,
            )
            .unwrap()
            .appointments
            .into_iter()
            .filter(|card| card.status == "scheduled" && card.flow.is_none())
            .map(|card| card.appointment_id)
            .take(count)
            .collect::<Vec<_>>()
        })
        .await
        .unwrap();
    assert_eq!(found.len(), count);
    found
}

async fn stored_event(store: &Store, event_id: String) -> (String, String) {
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT appointment_id, type FROM appointment_event WHERE id = ?1",
                    [event_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn stored_columns(store: &Store, appointment_id: &str) -> (String, String) {
    let appointment_id = appointment_id.to_string();
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT status, confirmation FROM appointment WHERE id = ?1",
                    [appointment_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn assert_projection_matches_replay(
    store: &Store,
    appointment_id: &str,
    status: &str,
    confirmation: &str,
) {
    let appointment_id = appointment_id.to_string();
    let status = status.to_string();
    let confirmation = confirmation.to_string();
    store
        .call(move |db| {
            let stored: (String, String) = db
                .conn()
                .query_row(
                    "SELECT status, confirmation FROM appointment WHERE id = ?1",
                    [&appointment_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            let rebuilt = schedule::rebuild_state(db, &appointment_id).unwrap();
            let replayed = (
                rebuilt.status.as_str().to_string(),
                rebuilt.confirmation.as_str().to_string(),
            );
            assert_eq!(stored, replayed);
            assert_eq!(stored, (status, confirmation));
        })
        .await
        .unwrap();
}

async fn event_count(store: &Store, appointment_id: &str) -> i64 {
    let appointment_id = appointment_id.to_string();
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM appointment_event WHERE appointment_id = ?1",
                    [appointment_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn cancelled_ids(store: &Store) -> Vec<String> {
    store
        .call(|db| {
            schedule::cancelled_list(
                db,
                &Reader {
                    user_id: DEMO_USER_ID,
                },
            )
            .unwrap()
        })
        .await
        .unwrap()
}

fn day_book_ids(book: &Value) -> Vec<String> {
    book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|card| card["appointment_id"].as_str().unwrap().to_string())
        .collect()
}

fn local_range<'a>(starts: &'a str, ends: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn provider_segment<'a>(segments: &'a [Value], role: &str) -> Option<ResourceSegment<'a>> {
    let segment = segments.iter().find(|segment| segment["role"] == role)?;
    Some(ResourceSegment {
        resource_id: segment["provider_id"].as_str()?,
        range: local_range(
            segment["starts_local"].as_str()?,
            segment["ends_local"].as_str()?,
        ),
    })
}

async fn book_same_slot(store: &Store, card: &Value) -> String {
    let patient_id = card["patient_id"].as_str().unwrap().to_string();
    let starts = card["starts_local"].as_str().unwrap().to_string();
    let ends = card["ends_local"].as_str().unwrap().to_string();
    let operatory_id = card["operatory_id"].as_str().unwrap().to_string();
    let segments = card["provider_segments"].as_array().unwrap().clone();
    store
        .call(move |db| {
            let visit = local_range(&starts, &ends);
            schedule::book_appointment(
                db,
                &CommandRequest {
                    user_id: DEMO_USER_ID,
                    idempotency_key: "book-freed-slot",
                    request_hash: "book-freed-slot",
                },
                &NewAppointment {
                    patient_id: &patient_id,
                    office_id: DEMO_OFFICE_ID,
                    visit,
                    operatory: Some(ResourceSegment {
                        resource_id: &operatory_id,
                        range: visit,
                    }),
                    dentist: provider_segment(&segments, "dentist"),
                    hygienist: provider_segment(&segments, "hygienist"),
                    appointment_type_id: None,
                },
            )
            .unwrap()
            .appointment_id
        })
        .await
        .unwrap()
}

fn appointment_step(appointment_id: &str, step: &str, cookie: &str) -> Request<Body> {
    post(
        &format!("/api/appointments/{appointment_id}/{step}"),
        Some(cookie),
    )
}

#[tokio::test]
async fn confirm_no_show_and_cancel_return_the_appended_event_id() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let ids = open_visits(&store, 3).await;
    let confirmed_id = ids[0].clone();
    let missed_id = ids[1].clone();
    let cancelled_id = ids[2].clone();
    let missed_confirmation = stored_columns(&store, &missed_id).await.1;
    let cancelled_confirmation = stored_columns(&store, &cancelled_id).await.1;

    let confirmed = send(&app, appointment_step(&confirmed_id, "confirm", &cookie)).await;
    assert_eq!(confirmed.status, StatusCode::OK);
    let confirmed_event = confirmed.json()["event_id"].as_str().unwrap().to_string();
    assert_eq!(confirmed_event.len(), 26);
    assert_eq!(
        stored_event(&store, confirmed_event).await,
        (confirmed_id.clone(), "confirmed".to_string())
    );
    assert_projection_matches_replay(&store, &confirmed_id, "scheduled", "confirmed").await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == confirmed_id)
        .unwrap();
    assert_eq!(card["status"], "scheduled");
    assert_eq!(card["confirmation"], "confirmed");

    let missed = send(&app, appointment_step(&missed_id, "no-show", &cookie)).await;
    assert_eq!(missed.status, StatusCode::OK);
    let missed_event = missed.json()["event_id"].as_str().unwrap().to_string();
    assert_eq!(missed_event.len(), 26);
    assert_eq!(
        stored_event(&store, missed_event).await,
        (missed_id.clone(), "no-show".to_string())
    );
    assert_projection_matches_replay(&store, &missed_id, "no-show", &missed_confirmation).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let missed_card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == missed_id)
        .unwrap()
        .clone();
    assert_eq!(missed_card["status"], "no-show");
    assert!(missed_card["operatory_id"].is_string());
    assert!(
        !missed_card["provider_segments"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let replacement = book_same_slot(&store, &missed_card).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    assert!(day_book_ids(&book).contains(&missed_id));
    assert!(day_book_ids(&book).contains(&replacement));
    let missed_again = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == missed_id)
        .unwrap();
    assert_eq!(missed_again["status"], "no-show");
    assert!(cancelled_ids(&store).await.contains(&missed_id));

    let cancelled = send(&app, appointment_step(&cancelled_id, "cancel", &cookie)).await;
    assert_eq!(cancelled.status, StatusCode::OK);
    let cancelled_event = cancelled.json()["event_id"].as_str().unwrap().to_string();
    assert_eq!(cancelled_event.len(), 26);
    assert_eq!(
        stored_event(&store, cancelled_event.clone()).await,
        (cancelled_id.clone(), "cancelled".to_string())
    );
    assert_projection_matches_replay(&store, &cancelled_id, "cancelled", &cancelled_confirmation)
        .await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    assert!(!day_book_ids(&book).contains(&cancelled_id));
    assert!(day_book_ids(&book).contains(&confirmed_id));
    let listed = cancelled_ids(&store).await;
    assert!(listed.contains(&cancelled_id));
    assert!(listed.contains(&missed_id));
    let repeated = send(&app, appointment_step(&cancelled_id, "cancel", &cookie)).await;
    assert_eq!(repeated.status, StatusCode::CONFLICT);
    assert_eq!(repeated.json()["error"], "appointment_already_closed");
    assert_eq!(repeated.json()["message"], "That visit is already closed.");
    assert_eq!(
        stored_event(&store, cancelled_event.clone()).await.1,
        "cancelled"
    );
}

#[tokio::test]
async fn posting_left_message_returns_the_event_id_and_the_day_book_card_reads_left_message() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let visit_id = store
        .call(|db| {
            let date = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            day_book::day_book(
                db,
                &Reader {
                    user_id: DEMO_USER_ID,
                },
                DEMO_OFFICE_ID,
                date,
            )
            .unwrap()
            .appointments
            .into_iter()
            .find(|card| {
                card.status == "scheduled"
                    && card.flow.is_none()
                    && card.confirmation == "unconfirmed"
            })
            .map(|card| card.appointment_id)
            .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        stored_columns(&store, &visit_id).await,
        ("scheduled".to_string(), "unconfirmed".to_string())
    );

    let reply = send(&app, appointment_step(&visit_id, "left-message", &cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let event_id = reply.json()["event_id"].as_str().unwrap().to_string();
    assert_eq!(event_id.len(), 26);
    assert_eq!(
        stored_event(&store, event_id.clone()).await,
        (visit_id.clone(), "left message".to_string())
    );
    assert_projection_matches_replay(&store, &visit_id, "scheduled", "left message").await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == visit_id)
        .unwrap();
    assert_eq!(card["status"], "scheduled");
    assert_eq!(card["confirmation"], "left message");
    assert_eq!(card["undo"]["event_id"], event_id);
    let actions: Vec<&str> = card["allowed_actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(actions.contains(&"left_message"));
    assert!(actions.contains(&"confirm"));

    let undone = send(&app, undo_request(&visit_id, &event_id, &cookie)).await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_projection_matches_replay(&store, &visit_id, "scheduled", "unconfirmed").await;

    let confirmed = send(&app, appointment_step(&visit_id, "confirm", &cookie)).await;
    assert_eq!(confirmed.status, StatusCode::OK);
    let refused = send(&app, appointment_step(&visit_id, "left-message", &cookie)).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "flow_step_already_recorded");
    assert_eq!(refused.json()["message"], "That step is already recorded.");
    assert_projection_matches_replay(&store, &visit_id, "scheduled", "confirmed").await;
    let book_after = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card_after = book_after["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == visit_id)
        .unwrap();
    let actions_after: Vec<&str> = card_after["allowed_actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(!actions_after.contains(&"left_message"));
    assert!(!actions_after.contains(&"confirm"));
    let outcomes: Vec<String> = store
        .call(|db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome FROM audit_event \
                     WHERE action = 'leave_message' ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(outcomes, vec!["success".to_string(), "failed".to_string()]);
}

#[tokio::test]
async fn confirm_no_show_and_cancel_without_schedule_book_are_forbidden() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
                    [TECHNICIAN],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let appointment_id = scheduled_today(&store).await;
    let before = event_count(&store, &appointment_id).await;
    let cookie = send(&app, sign_in_request(TECHNICIAN)).await.session_pair();
    for step in ["confirm", "left-message", "no-show", "cancel"] {
        let reply = send(&app, appointment_step(&appointment_id, step, &cookie)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{step}");
        assert_eq!(reply.json()["error"], "forbidden");
    }
    assert_eq!(event_count(&store, &appointment_id).await, before);
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "scheduled");
}

const BOOK_CLERK: &str = "01JD0000000000000000009996";
const FLOW_ONLY: &str = "01JD0000000000000000009995";
const BOOK_ONLY_ROLE: &str = "01JD0000000000000000009994";

fn undo_request(appointment_id: &str, event_id: &str, cookie: &str) -> Request<Body> {
    post_json(
        &format!("/api/appointments/{appointment_id}/undo"),
        Some(cookie),
        json!({ "event_id": event_id }),
    )
}

#[tokio::test]
async fn undo_returns_the_appended_event_id() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK);
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let undone = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_eq!(undone.status, StatusCode::OK);
    let undone_event = undone.json()["event_id"].as_str().unwrap().to_string();
    assert_eq!(arrived_event.len(), 26);
    assert_eq!(undone_event.len(), 26);
    let stored: (String, String) = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT type, undoes_event_id FROM appointment_event WHERE id = ?1",
                    [undone_event],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(stored, ("undone".to_string(), arrived_event));
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appointment_id)
        .unwrap();
    assert!(card["flow"].is_null());
}

#[tokio::test]
async fn an_undo_body_with_a_stray_field_is_malformed_and_undoes_nothing() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let before = event_count(&store, &appointment_id).await;
    let stray = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/undo"),
            Some(&cookie),
            json!({ "event_id": arrived_event, "appointment_id": "another-visit", "dry_run": true }),
        ),
    )
    .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(stray.json()["error"], "malformed_body");
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn undo_with_either_schedule_permission_still_refuses_another_users_event() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Book only')",
                    [BOOK_ONLY_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'schedule.book')",
                    [BOOK_ONLY_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Book Clerk')",
                    [BOOK_CLERK],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) VALUES ('01JA' || hex(randomblob(11)), ?1, ?2, '2020-01-01')",
                    [BOOK_CLERK, BOOK_ONLY_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Flow Only')",
                    [FLOW_ONLY],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'ast'",
                    [FLOW_ONLY],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let ids = open_visits(&store, 2).await;
    let arrived_id = ids[0].clone();
    let cancelled_id = ids[1].clone();
    let demo = send(&app, sign_in_request(DEMO_USER_ID))
        .await
        .session_pair();
    let arrived = send(&app, appointment_step(&arrived_id, "arrive", &demo)).await;
    assert_eq!(arrived.status, StatusCode::OK);
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let cancelled = send(&app, appointment_step(&cancelled_id, "cancel", &demo)).await;
    assert_eq!(cancelled.status, StatusCode::OK);
    let cancelled_event = cancelled.json()["event_id"].as_str().unwrap().to_string();
    let before_arrived = event_count(&store, &arrived_id).await;
    let before_cancelled = event_count(&store, &cancelled_id).await;

    let book_cookie = send(&app, sign_in_request(BOOK_CLERK)).await.session_pair();
    let book_only = send(
        &app,
        undo_request(&arrived_id, &arrived_event, &book_cookie),
    )
    .await;
    assert_eq!(book_only.status, StatusCode::CONFLICT);
    assert_eq!(book_only.json()["error"], "undo_by_another_user");

    let flow_cookie = send(&app, sign_in_request(FLOW_ONLY)).await.session_pair();
    let flow_only = send(
        &app,
        undo_request(&cancelled_id, &cancelled_event, &flow_cookie),
    )
    .await;
    assert_eq!(flow_only.status, StatusCode::CONFLICT);
    assert_eq!(flow_only.json()["error"], "undo_by_another_user");
    assert_eq!(event_count(&store, &arrived_id).await, before_arrived);
    assert_eq!(event_count(&store, &cancelled_id).await, before_cancelled);
    assert_eq!(stored_columns(&store, &arrived_id).await.0, "scheduled");
    assert_eq!(stored_columns(&store, &cancelled_id).await.0, "cancelled");
}

#[tokio::test]
async fn undo_of_a_cancellation_names_the_appointment_holding_the_slot() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appointment_id)
        .unwrap()
        .clone();
    let cancelled = send(&app, appointment_step(&appointment_id, "cancel", &cookie)).await;
    assert_eq!(cancelled.status, StatusCode::OK);
    let cancelled_event = cancelled.json()["event_id"].as_str().unwrap().to_string();
    let other = book_same_slot(&store, &card).await;
    let refused = send(
        &app,
        undo_request(&appointment_id, &cancelled_event, &cookie),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert_eq!(refused.json()["error"], "slot_conflict");
    assert_eq!(refused.json()["override_allowed"], false);
    assert_eq!(refused.json().get("role"), None);
    assert_eq!(refused.json()["message"], "That time is no longer free.");
    let holder = refused.json()["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|conflict| conflict["appointment_id"] == other && conflict["role"] == "operatory")
        .unwrap_or_else(|| panic!("expected the holder to be named, {}", refused.text()))
        .clone();
    assert_eq!(holder["patient_name"], card["patient_name"]);
    assert_eq!(holder["starts_local"], card["starts_local"]);
    assert_eq!(holder["ends_local"], card["ends_local"]);
    assert_eq!(holder["office_id"], DEMO_OFFICE_ID);
    assert!(!holder["patient_name"].as_str().unwrap().is_empty());
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "cancelled");
}

const OTHER_DESK: &str = "01JD0000000000000000009993";

fn assert_refusal(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.text());
    assert_eq!(reply.json()["error"], code);
    assert_eq!(reply.json()["message"], message);
}

#[tokio::test]
async fn arriving_twice_says_that_step_is_already_recorded() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let before = event_count(&store, &appointment_id).await;
    let repeated = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_refusal(
        &repeated,
        "flow_step_already_recorded",
        "That step is already recorded.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn arriving_after_the_patient_is_seated_is_out_of_order() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let seated = send(&app, appointment_step(&appointment_id, "seat", &cookie)).await;
    assert_eq!(seated.status, StatusCode::OK, "{}", seated.text());
    let before = event_count(&store, &appointment_id).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_refusal(&arrived, "flow_out_of_order", "That step is out of order.");
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn a_no_show_after_the_patient_has_arrived_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let before = event_count(&store, &appointment_id).await;
    let missed = send(&app, appointment_step(&appointment_id, "no-show", &cookie)).await;
    assert_refusal(
        &missed,
        "no_show_after_visit_started",
        "A no-show cannot be marked after the visit has started.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "scheduled");
}

#[tokio::test]
async fn cancelling_after_check_out_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    for step in ["arrive", "seat", "check-out"] {
        let reply = send(&app, appointment_step(&appointment_id, step, &cookie)).await;
        assert_eq!(reply.status, StatusCode::OK, "{step} {}", reply.text());
    }
    let before = event_count(&store, &appointment_id).await;
    let cancelled = send(&app, appointment_step(&appointment_id, "cancel", &cookie)).await;
    assert_refusal(
        &cancelled,
        "cancel_after_check_out",
        "A visit cannot be cancelled after check-out.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "completed");
}

#[tokio::test]
async fn seating_a_cancelled_visit_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let cancelled = send(&app, appointment_step(&appointment_id, "cancel", &cookie)).await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.text());
    let before = event_count(&store, &appointment_id).await;
    let seated = send(&app, appointment_step(&appointment_id, "seat", &cookie)).await;
    assert_refusal(
        &seated,
        "appointment_not_scheduled",
        "That visit is not on the schedule.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "cancelled");
}

#[tokio::test]
async fn a_no_show_on_a_completed_visit_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let appointment_id_for_update = appointment_id.clone();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE appointment SET status = 'completed' WHERE id = ?1",
                    [appointment_id_for_update],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let before = event_count(&store, &appointment_id).await;
    let missed = send(&app, appointment_step(&appointment_id, "no-show", &cookie)).await;
    assert_refusal(
        &missed,
        "appointment_completed",
        "That visit is already completed.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
    assert_eq!(stored_columns(&store, &appointment_id).await.0, "completed");
}

#[tokio::test]
async fn undoing_an_undo_event_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let undone = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.text());
    let undone_event = undone.json()["event_id"].as_str().unwrap().to_string();
    let before = event_count(&store, &appointment_id).await;
    let refused = send(&app, undo_request(&appointment_id, &undone_event, &cookie)).await;
    assert_refusal(
        &refused,
        "event_not_undoable",
        "That event cannot be undone.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn undoing_the_same_event_twice_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let undone = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.text());
    let before = event_count(&store, &appointment_id).await;
    let refused = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_refusal(
        &refused,
        "event_already_undone",
        "That event is already undone.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn undoing_an_event_that_is_not_the_latest_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let seated = send(&app, appointment_step(&appointment_id, "seat", &cookie)).await;
    assert_eq!(seated.status, StatusCode::OK, "{}", seated.text());
    let before = event_count(&store, &appointment_id).await;
    let refused = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_refusal(
        &refused,
        "not_the_latest_event",
        "Only the latest event can be undone.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn undoing_an_event_recorded_by_someone_else_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Other Desk')",
                    [OTHER_DESK],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'fd'",
                    [OTHER_DESK],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    let other = send(&app, sign_in_request(OTHER_DESK)).await.session_pair();
    let before = event_count(&store, &appointment_id).await;
    let refused = send(&app, undo_request(&appointment_id, &arrived_event, &other)).await;
    assert_refusal(
        &refused,
        "undo_by_another_user",
        "Only the person who recorded that event can undo it.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

#[tokio::test]
async fn undoing_an_event_on_a_later_day_is_refused() {
    let (app, store, cookie) = signed_in_demo_app().await;
    let appointment_id = scheduled_today(&store).await;
    let arrived = send(&app, appointment_step(&appointment_id, "arrive", &cookie)).await;
    assert_eq!(arrived.status, StatusCode::OK, "{}", arrived.text());
    let arrived_event = arrived.json()["event_id"].as_str().unwrap().to_string();
    store
        .call({
            let arrived_event = arrived_event.clone();
            move |db| {
                db.conn()
                    .execute_batch("DROP TRIGGER appointment_event_no_update")
                    .unwrap();
                db.conn()
                    .execute(
                        "UPDATE appointment_event SET occurred_at = '2020-01-01T12:00:00.000Z' \
                     WHERE id = ?1",
                        [arrived_event],
                    )
                    .unwrap();
            }
        })
        .await
        .unwrap();
    let before = event_count(&store, &appointment_id).await;
    let refused = send(&app, undo_request(&appointment_id, &arrived_event, &cookie)).await;
    assert_refusal(
        &refused,
        "undo_not_on_event_day",
        "That event can only be undone on the day it was recorded.",
    );
    assert_eq!(event_count(&store, &appointment_id).await, before);
}

struct DemoIds {
    patient: String,
    person: String,
    insurance_plan: String,
    chart: String,
    appointment: String,
    operatory: String,
    provider: String,
    own_provider: String,
    appointment_type: String,
    starts_local: String,
    today: String,
    plan_version: String,
    intake_request: String,
    web_submission: String,
    staff_task: String,
    saved_worklist: String,
}

const MISSING_EXAM: &str = "no-such-exam";
const MISSING_DOCUMENT: &str = "no-such-document";

async fn seed_saved_worklist(store: &Store) -> String {
    store
        .call(|db| {
            prakari::saved_worklists::create_saved_worklist(
                db,
                &prakari::commands::CommandRequest {
                    user_id: DEMO_USER_ID,
                    idempotency_key: "query-strictness-saved-worklist",
                    request_hash: "query-strictness-saved-worklist",
                },
                &prakari::saved_worklists::NewSavedWorklist {
                    name: "Query Strictness Worklist",
                    source_report: "unconfirmed",
                    filters: &prakari::saved_worklists::SavedWorklistFilters::default(),
                    columns: &[],
                    sort_column: None,
                    sort_dir: prakari::saved_worklists::SortDir::Asc,
                    shared: true,
                },
            )
            .unwrap()
            .id
        })
        .await
        .unwrap()
}

async fn seed_staff_task(store: &Store, patient_id: &str) -> String {
    let patient_id = patient_id.to_string();
    store
        .call(move |db| {
            prakari::tasks::create_staff_task(
                db,
                &prakari::commands::CommandRequest {
                    user_id: DEMO_USER_ID,
                    idempotency_key: "query-strictness-staff-task",
                    request_hash: "query-strictness-staff-task",
                },
                &prakari::tasks::NewStaffTask {
                    office_id: DEMO_OFFICE_ID,
                    patient_id: Some(&patient_id),
                    entity_kind: prakari::tasks::TaskEntityKind::Patient,
                    entity_id: Some(&patient_id),
                    title: "Query strictness task",
                    notes: None,
                    priority: prakari::tasks::TaskPriority::Important,
                    assigned_user_id: Some(DEMO_USER_ID),
                    assigned_role_id: None,
                    due_on: None,
                },
            )
            .unwrap()
            .task
            .id
        })
        .await
        .unwrap()
}

async fn seed_web_submission(store: &Store) -> String {
    store
        .call(|db| {
            prakari::web_staging::stage_web_submission(
                db,
                &prakari::web_staging::NewWebSubmission {
                    office_id: DEMO_OFFICE_ID,
                    source: "website",
                    external_id: "query-strictness-sub-1",
                    kind: prakari::web_staging::WebSubmissionKind::IntakeForm,
                    raw_json: r#"{"first_name":"Query","last_name":"Sub"}"#,
                },
            )
            .unwrap()
            .id
        })
        .await
        .unwrap()
}

async fn seed_intake_request(store: &Store, appointment_type_id: &str) -> String {
    let appointment_type_id = appointment_type_id.to_string();
    store
        .call(move |db| {
            let id = "01JD00000000000000000099QT".to_string();
            db.conn()
                .execute(
                    "INSERT INTO web_intake_request (
                        id, office_id, first_name, last_name, birth_date,
                        requested_appointment_type_id, pre_arrival_forms_completed,
                        status, submitted_at
                     ) VALUES (?1, ?2, 'Query', 'Patient', '1991-02-03', ?3, 0, 'pending', '2026-11-25T10:00:00Z')",
                    [id.as_str(), DEMO_OFFICE_ID, appointment_type_id.as_str()],
                )
                .unwrap();
            id
        })
        .await
        .unwrap()
}

async fn save_plan_version(store: &Store, chart_id: &str) -> String {
    let chart_id = chart_id.to_string();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'dds'",
                    [DEMO_MANAGER_USER_ID],
                )
                .unwrap();
            plans::save_plan_version(
                db,
                &CommandRequest {
                    user_id: DEMO_MANAGER_USER_ID,
                    idempotency_key: "plan-for-query-test",
                    request_hash: "plan-for-query-test",
                },
                &PlanVersion {
                    plan: PlanTarget::NewPlan {
                        chart_id: &chart_id,
                    },
                    label: "Query",
                    items: &[],
                },
            )
            .unwrap()
            .version_id
        })
        .await
        .unwrap()
}

async fn demo_ids(app: &Router, store: &Store, cookie: &str) -> DemoIds {
    let today = today(store).await;
    let book = send(app, get(&day_book_path(&today), Some(cookie)))
        .await
        .json();
    let card = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["operatory_id"].is_string() && card["appointment_type"].is_object())
        .unwrap()
        .clone();
    let text = |value: &Value| value.as_str().unwrap().to_string();
    let chart = text(&card["chart_id"]);
    let providers = send(
        app,
        get(
            &format!("/api/providers?office_id={DEMO_OFFICE_ID}"),
            Some(cookie),
        ),
    )
    .await
    .json();
    let patient = text(&card["patient_id"]);
    let registration = send(
        app,
        get(
            &format!("/api/patients/{patient}/registration"),
            Some(cookie),
        ),
    )
    .await
    .json();
    let plans = send(app, get("/api/insurance-plans", Some(cookie)))
        .await
        .json();
    let appointment_type = text(&card["appointment_type"]["id"]);
    let plan_version = save_plan_version(store, &chart).await;
    let intake_request = seed_intake_request(store, &appointment_type).await;
    let web_submission = seed_web_submission(store).await;
    let staff_task = seed_staff_task(store, &patient).await;
    let saved_worklist = seed_saved_worklist(store).await;
    DemoIds {
        patient,
        person: text(&registration["person_id"]),
        insurance_plan: text(&plans[0]["insurance_plan_id"]),
        appointment: text(&card["appointment_id"]),
        operatory: text(&card["operatory_id"]),
        provider: text(&providers[0]["id"]),
        own_provider: text(&card["provider_segments"][0]["provider_id"]),
        appointment_type,
        starts_local: text(&card["starts_local"]),
        plan_version,
        intake_request,
        web_submission,
        staff_task,
        saved_worklist,
        chart,
        today,
    }
}

fn query_routes(ids: &DemoIds) -> Vec<(&'static str, String)> {
    let office = format!("office_id={DEMO_OFFICE_ID}");
    let DemoIds {
        patient,
        person,
        insurance_plan,
        chart,
        appointment,
        operatory,
        provider,
        own_provider,
        appointment_type,
        starts_local,
        today,
        plan_version,
        intake_request,
        saved_worklist,
        ..
    } = ids;
    vec![
        ("PermissionsQuery", format!("/api/permissions?{office}")),
        ("WaitlistQuery", format!("/api/waitlist?{office}")),
        ("TasksQuery", format!("/api/tasks?{office}")),
        (
            "WorkflowRunsQuery",
            "/api/workflows/runs?limit=10".to_string(),
        ),
        (
            "WorkflowApprovalsQuery",
            "/api/workflows/approvals?pending_only=true".to_string(),
        ),
        (
            "WorkflowAlertsQuery",
            format!("/api/workflows/alerts?{office}&active_only=true"),
        ),
        (
            "DiagnosticsQuery",
            "/api/diagnostics/snapshot?format=json".to_string(),
        ),
        (
            "DailyExceptionsQuery",
            format!("/api/daily-exceptions?{office}"),
        ),
        (
            "PatientTasksQuery",
            format!("/api/patients/{patient}/tasks?status=open"),
        ),
        (
            "PatientReliabilityQuery",
            format!("/api/patients/{patient}/reliability?{office}"),
        ),
        (
            "DayBookQuery",
            format!("/api/day-book?{office}&date={today}"),
        ),
        (
            "GapCandidatesHttpQuery",
            format!(
                "/api/schedule/gap-candidates?{office}&date={today}&operatory_id={operatory}&start_local={today}T10:00:00&duration_minutes=60"
            ),
        ),
        (
            "MonthOpeningsHttpQuery",
            format!(
                "/api/schedule/month-openings?{office}&month={}",
                &today[..7]
            ),
        ),
        (
            "OpeningsQuery",
            format!(
                "/api/openings?{office}&date={today}&minutes=30&appointment_type_id={appointment_type}&provider_id={provider}&provider_id={provider}"
            ),
        ),
        ("PeopleSearchQuery", "/api/people?q=amy&limit=5".to_string()),
        (
            "PeopleSearchQuery",
            "/api/persons?q=amy&limit=5".to_string(),
        ),
        (
            "CampaignRecipientsQuery",
            "/api/outreach/campaign-recipients?channel=text".to_string(),
        ),
        (
            "CoverageOrderSuggestionQuery",
            format!(
                "/api/patients/{patient}/coverage-order-suggestion?insurance_plan_id={insurance_plan}&subscriber_person_id={person}&subscriber_relationship=self&effective_from={today}"
            ),
        ),
        (
            "FamilyStatementQuery",
            format!("/api/patients/{patient}/family-statement?through={today}"),
        ),
        (
            "RecordBundleQuery",
            format!("/api/patients/{patient}/record-bundle?reason=billing+dispute"),
        ),
        (
            "DaySheetQuery",
            format!("/api/day-sheet?{office}&day={today}"),
        ),
        (
            "ReportQuery",
            format!("/api/reports/production?from={today}&to={today}&group_by=month"),
        ),
        ("HuddleQuery", format!("/api/huddle?{office}&date={today}")),
        (
            "ScorecardQuery",
            format!("/api/scorecard?from={today}&to={today}&{office}"),
        ),
        (
            "ScorecardQuery",
            format!("/api/scorecard/trends?from={today}&to={today}&{office}"),
        ),
        (
            "SavedWorklistRunQuery",
            format!("/api/worklists/saved/{saved_worklist}/run?format=csv"),
        ),
        ("OfficeQuery", format!("/api/providers?{office}")),
        ("OfficeQuery", format!("/api/appointment-types?{office}")),
        (
            "BookingProvidersHttpQuery",
            format!(
                "/api/booking-providers?{office}&date={today}&appointment_type_id={appointment_type}&patient_id={patient}"
            ),
        ),
        (
            "BookingOpeningsHttpQuery",
            format!(
                "/api/booking-openings?{office}&appointment_type_id={appointment_type}&patient_id={patient}&minutes=30&from={today}&through={today}&provider=first_available&exam_dentist=none&appointment_id={appointment}"
            ),
        ),
        (
            "MoveCheckHttpQuery",
            format!(
                "/api/appointments/{appointment}/move-check?starts_local={starts_local}&minutes=30&operatory_id={operatory}&provider_id={own_provider}"
            ),
        ),
        (
            "ChartStateQuery",
            format!(
                "/api/charts/{chart}/state?as_of={today}&plan_version_id={plan_version}&plan_view=current"
            ),
        ),
        (
            "ChartSummaryQuery",
            format!("/api/charts/{chart}/summary?deciding={plan_version}"),
        ),
        (
            "ChartEstimateQuery",
            format!("/api/charts/{chart}/estimate?provider_id={provider}"),
        ),
        (
            "PerioExamsQuery",
            format!("/api/charts/{chart}/perio/exams?on={today}"),
        ),
        (
            "ClosurePreviewQuery",
            format!("/api/offices/{DEMO_OFFICE_ID}/closures/preview?on={today}"),
        ),
        (
            "OfficeQuery",
            format!("/api/charts/{chart}/bookable-plan-items?{office}"),
        ),
        (
            "OfficeQuery",
            format!("/api/charts/{chart}/booking-history?{office}"),
        ),
        (
            "OnlineIntakeOfficeQuery",
            format!("/api/online-booking/rules?{office}"),
        ),
        (
            "OnlineOpeningsQuery",
            format!("/api/online-booking/openings?{office}&from={today}&through={today}"),
        ),
        (
            "OnlineIntakeOfficeQuery",
            format!("/api/online-booking/intake-requests?{office}"),
        ),
        (
            "RequestOpeningsQuery",
            format!(
                "/api/online-booking/intake-requests/{intake_request}/openings?from={today}&through={today}"
            ),
        ),
        (
            "WebSubmissionsQuery",
            format!("/api/web-staging/submissions?{office}&outcome=pending"),
        ),
        (
            "V1DateRangeQuery",
            format!("/api/v1/production?from={today}&to={today}"),
        ),
        (
            "V1DateRangeQuery",
            format!("/api/v1/appointments?from={today}&to={today}"),
        ),
        (
            "OfflineClockStatusQuery",
            format!("/api/offline/clock-status?{office}&office_pc_id=front-desk-pc-1"),
        ),
        (
            "OfflineCommandsQuery",
            "/api/offline/commands?flag_threshold_ms=5000".to_string(),
        ),
    ]
}

static APP_SOURCE: LazyLock<String> = LazyLock::new(|| {
    let mut modules = source_files_under(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app"));
    modules.sort();
    let mut source = include_str!("../../src/app.rs").to_string();
    for module in modules {
        source.push_str(&std::fs::read_to_string(module).unwrap());
    }
    source
});
const QUERY_EXTRACTORS: [&str; 3] = ["Params<", "RawQuery", "Query<"];

const OTHER_QUERY_READERS: [&str; 3] = ["Uri", "OriginalUri", "Request"];

struct GetRoute {
    template: String,
    reads_query: bool,
}

fn balanced_after_open(text: &str) -> &str {
    let mut depth = 1;
    for (index, character) in text.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[..index];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced parentheses in app.rs after {}", &text[..40]);
}

fn handler_arguments(handler: &str) -> &'static str {
    let header = format!("fn {handler}(");
    let start = APP_SOURCE
        .match_indices(&header)
        .find(|(index, _)| {
            let before = &APP_SOURCE.as_str()[..*index];
            before.ends_with("async ") || before.ends_with('\n')
        })
        .unwrap_or_else(|| panic!("no fn {handler} in app.rs for a GET route; extend the scan"))
        .0;
    balanced_after_open(&APP_SOURCE.as_str()[start + header.len()..])
}

fn takes_a_query_extractor(arguments: &str) -> bool {
    QUERY_EXTRACTORS
        .iter()
        .any(|extractor| arguments.contains(extractor))
}

fn reads_the_query_another_way(arguments: &str) -> Option<&'static str> {
    OTHER_QUERY_READERS.into_iter().find(|reader| {
        arguments
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| word == *reader)
    })
}

#[test]
fn handlers_that_take_the_uri_or_the_request_are_found_in_every_spelling() {
    let plain_uri = "State(app): State<AppState>, uri: Uri";
    let qualified_uri = "uri: axum::http::Uri";
    let original = "original: OriginalUri";
    let qualified_original = "axum::extract::OriginalUri(uri): axum::extract::OriginalUri";
    let request = "State(app): State<AppState>, request: Request";
    let qualified_request = "request: axum::extract::Request<Body>";
    let split_across_lines = "\n    State(app): State<AppState>,\n    request: axum::http::Request<\n        Body,\n    >,\n";
    let none = "State(app): State<AppState>, Path(id): Path<String>, uri_text: String, caller: Authenticated, Params(query): Params<DayBookQuery>";
    assert_eq!(reads_the_query_another_way(plain_uri), Some("Uri"));
    assert_eq!(reads_the_query_another_way(qualified_uri), Some("Uri"));
    assert_eq!(reads_the_query_another_way(original), Some("OriginalUri"));
    assert_eq!(
        reads_the_query_another_way(qualified_original),
        Some("OriginalUri")
    );
    assert_eq!(reads_the_query_another_way(request), Some("Request"));
    assert_eq!(
        reads_the_query_another_way(qualified_request),
        Some("Request")
    );
    assert_eq!(
        reads_the_query_another_way(split_across_lines),
        Some("Request")
    );
    assert_eq!(reads_the_query_another_way(none), None);
}

fn custom_extractors_in(source: &str) -> Vec<String> {
    source
        .match_indices("impl")
        .filter_map(|(index, _)| {
            let header = source[index..].split('{').next().unwrap();
            let is_extractor =
                header.contains("FromRequestParts<") || header.contains("FromRequest<");
            is_extractor.then(|| header.rsplit(" for ").next().unwrap().trim().to_string())
        })
        .collect()
}

fn source_files_under(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(source_files_under(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files
}

fn api_source_files() -> Vec<PathBuf> {
    source_files_under(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
}

#[test]
fn the_only_custom_extractors_under_api_src_are_params_and_authenticated() {
    let mut implemented: Vec<String> = api_source_files()
        .iter()
        .flat_map(|file| custom_extractors_in(&std::fs::read_to_string(file).unwrap()))
        .collect();
    implemented.sort_unstable();
    assert_eq!(
        implemented,
        ["Authenticated<REPORT>", "Params<T>", "StrictJson<T>"],
        "a new extractor can read the query where the scan cannot see it: read the query through Params, or teach the scan about the new extractor"
    );
}

#[test]
fn the_extractor_scan_reads_every_rust_file_under_api_src() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = api_source_files();
    assert!(!files.is_empty(), "no source file is scanned");
    assert!(
        files
            .iter()
            .any(|file| file.parent() != Some(root.as_path())),
        "files in a subdirectory are not scanned"
    );
    assert!(
        files.contains(&root.join("app.rs")),
        "app.rs, where the routes live, is not scanned"
    );
}

#[test]
fn a_custom_extractor_in_another_module_is_found_by_the_scan() {
    let in_session = "pub struct Viewer;\n\nimpl<S: Send + Sync> FromRequestParts<S> for Viewer {\n    type Rejection = ApiError;\n}\n";
    let whole_request = "impl FromRequest<AppState> for Upload {\n}";
    let none = "impl Display for Viewer {\n}";
    assert_eq!(custom_extractors_in(in_session), ["Viewer"]);
    assert_eq!(custom_extractors_in(whole_request), ["Upload"]);
    assert!(custom_extractors_in(none).is_empty());
}

#[test]
fn query_extractors_are_found_across_lines_and_through_paths() {
    let split_across_lines = "\n    State(app): State<AppState>,\n    caller: Authenticated,\n    Params(query): Params<DayBookQuery>,\n";
    let raw = "State(app): State<AppState>, RawQuery(raw): RawQuery";
    let qualified = "caller: Authenticated, axum::extract::Query(q): axum::extract::Query<Q>";
    let qualified_params = "q: crate::app::Params<Q>";
    let none = "State(app): State<AppState>, Path(id): Path<String>, caller: Authenticated";
    assert!(takes_a_query_extractor(split_across_lines));
    assert!(takes_a_query_extractor(raw));
    assert!(takes_a_query_extractor(qualified));
    assert!(takes_a_query_extractor(qualified_params));
    assert!(!takes_a_query_extractor(none));
}

fn get_routes() -> Vec<GetRoute> {
    let table = super::router_source::composed_router();
    table
        .split(".route(")
        .skip(1)
        .filter_map(|route| {
            let path = route.split('"').nth(1).unwrap();
            let handlers = route.split('"').nth(2).unwrap();
            let call = handlers.split("get(").nth(1)?;
            let named = call.split(')').next().unwrap().trim();
            assert!(
                named
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':'),
                "GET route {path} names its handler as {named:?}, which the scan cannot follow"
            );
            let handler = named.rsplit("::").next().unwrap();
            let arguments = handler_arguments(handler);
            if let Some(reader) = reads_the_query_another_way(arguments) {
                panic!(
                    "GET route {path} takes {reader} in {handler}: read the query through Params so the scan and the layer can see it"
                );
            }
            Some(GetRoute {
                template: format!("/api{path}"),
                reads_query: takes_a_query_extractor(arguments),
            })
        })
        .collect()
}

fn listed_query_routes() -> BTreeSet<String> {
    super::router_source::declared_query_routes()
}

fn tested_query_templates(ids: &DemoIds) -> BTreeSet<String> {
    query_routes(ids)
        .iter()
        .map(|(_, path)| {
            path.split('?')
                .next()
                .unwrap()
                .replace(&ids.patient, "{patient_id}")
                .replace(&ids.appointment, "{appointment_id}")
                .replace(&ids.chart, "{chart_id}")
                .replace(&ids.intake_request, "{request_id}")
                .replace(DEMO_OFFICE_ID, "{office_id}")
                .replace("/api/reports/production", "/api/reports/{name}")
                .replace(&ids.saved_worklist, "{worklist_id}")
        })
        .collect()
}

#[tokio::test]
async fn the_get_routes_that_read_a_query_are_the_ones_the_layer_lets_through_and_the_ones_tested()
{
    let (app, store, cookie, _share) = signed_in_manager_app().await;
    let ids = demo_ids(&app, &store, &cookie).await;
    let reading: BTreeSet<String> = get_routes()
        .into_iter()
        .filter(|route| route.reads_query)
        .map(|route| route.template)
        .collect();
    let lists = [
        ("declared .query_route(...) calls", listed_query_routes()),
        ("query_routes() in api.rs", tested_query_templates(&ids)),
    ];
    for (name, list) in lists {
        let lacking: Vec<_> = reading.difference(&list).collect();
        assert!(
            lacking.is_empty(),
            "{lacking:?} read a query in their handler but {name} lacks them"
        );
        let surplus: Vec<_> = list.difference(&reading).collect();
        assert!(
            surplus.is_empty(),
            "{name} has {surplus:?} but no GET handler there reads a query"
        );
    }
}

#[tokio::test]
async fn every_get_route_with_a_query_struct_refuses_an_undeclared_parameter_as_malformed() {
    let (app, store, cookie, _share) = signed_in_manager_app().await;
    let ids = demo_ids(&app, &store, &cookie).await;
    let v1_token = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            prakari::api_clients::create_api_client(
                db,
                &prakari::commands::CommandRequest {
                    user_id: &owner,
                    idempotency_key: "query-strictness-v1-client",
                    request_hash: "query-strictness-v1-client",
                },
                &prakari::api_clients::NewApiClient {
                    name: "Query Strictness Client",
                    scopes: &["report.production", "schedule.view"],
                    office_id: None,
                    acting_user_id: None,
                    rate_limit_per_minute: Some(60),
                    sandbox: false,
                },
            )
            .unwrap()
            .token
            .unwrap()
        })
        .await
        .unwrap();
    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_sign_in = send(&app, sign_in_request(&owner_id)).await;
    assert_eq!(owner_sign_in.status, StatusCode::OK);
    let owner_cookie = owner_sign_in.session_pair();
    for (name, path) in query_routes(&ids) {
        let accepted = if path.starts_with("/api/v1/") {
            send(
                &app,
                Request::builder()
                    .method(Method::GET)
                    .uri(&path)
                    .header(header::AUTHORIZATION, format!("Bearer {v1_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
        } else if path.starts_with("/api/offline/")
            || path.starts_with("/api/workflows/")
            || path.starts_with("/api/diagnostics/")
        {
            send(&app, get(&path, Some(&owner_cookie))).await
        } else {
            send(&app, get(&path, Some(&cookie))).await
        };
        assert_eq!(accepted.status, StatusCode::OK, "{name} {path}");
        let refused = if path.starts_with("/api/v1/") {
            send(
                &app,
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("{path}&misspelt=1"))
                    .header(header::AUTHORIZATION, format!("Bearer {v1_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
        } else if path.starts_with("/api/offline/")
            || path.starts_with("/api/workflows/")
            || path.starts_with("/api/diagnostics/")
        {
            send(
                &app,
                get(&format!("{path}&misspelt=1"), Some(&owner_cookie)),
            )
            .await
        } else {
            send(&app, get(&format!("{path}&misspelt=1"), Some(&cookie))).await
        };
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{name} {path}");
        assert_eq!(
            refused.json(),
            json!({ "error": "malformed_body" }),
            "{name} {path}"
        );
    }
}

#[tokio::test]
async fn every_get_route_without_a_query_struct_refuses_any_parameter_as_malformed() {
    let (app, store, cookie, _share) = signed_in_manager_app().await;
    let ids = demo_ids(&app, &store, &cookie).await;
    let mut checked = 0;
    for route in get_routes() {
        if route.reads_query {
            continue;
        }
        let path = route
            .template
            .replace("{patient_id}", &ids.patient)
            .replace("{chart_id}", &ids.chart)
            .replace("{appointment_id}", &ids.appointment)
            .replace("{exam_id}", MISSING_EXAM)
            .replace("{document_id}", MISSING_DOCUMENT)
            .replace("{coverage_id}", MISSING_DOCUMENT)
            .replace("{form_signature_id}", MISSING_DOCUMENT)
            .replace("{submission_id}", &ids.web_submission)
            .replace("{task_id}", &ids.staff_task)
            .replace("{rule_id}", MISSING_DOCUMENT)
            .replace("{run_id}", MISSING_DOCUMENT)
            .replace("{office_id}", prakari::demo::DEMO_OFFICE_ID);
        let accepted = send(&app, get(&path, Some(&cookie))).await;
        let manager_forbidden = path.ends_with("/claims/attachable-documents")
            || path == "/api/api-clients"
            || path == "/api/integrations"
            || path == "/api/hosted/replication-status"
            || path.starts_with("/api/workflows/")
            || path == "/api/messaging/outbound-pause"
            || path.ends_with("/billing-config");
        let v1_bearer_only = path == "/api/v1/sandbox/status" || path == "/api/v1/integrations";
        if manager_forbidden {
            assert_eq!(accepted.status, StatusCode::FORBIDDEN, "{path}");
            assert_eq!(accepted.json()["error"], json!("forbidden"), "{path}");
        } else if v1_bearer_only {
            assert_eq!(accepted.status, StatusCode::UNAUTHORIZED, "{path}");
        } else if !path.contains(MISSING_EXAM) && !path.contains(MISSING_DOCUMENT) {
            assert_eq!(accepted.status, StatusCode::OK, "{path}");
        }
        assert_ne!(accepted.status, StatusCode::BAD_REQUEST, "{path}");
        let empty = send(&app, get(&format!("{path}?"), Some(&cookie))).await;
        assert_eq!(empty.status, accepted.status, "{path}?");
        let refused = send(&app, get(&format!("{path}?x=1"), Some(&cookie))).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{path}?x=1");
        assert_eq!(
            refused.json(),
            json!({ "error": "malformed_body" }),
            "{path}?x=1"
        );
        checked += 1;
    }
    assert!(checked > 0);
}

fn head(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::HEAD)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn a_head_with_a_query_is_refused_like_a_get_unless_the_route_reads_one() {
    let (app, store, cookie, _share) = signed_in_manager_app().await;
    let ids = demo_ids(&app, &store, &cookie).await;
    let refused = send(&app, head("/api/mode?x=1", &cookie)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let bare = send(&app, head("/api/mode", &cookie)).await;
    assert_eq!(bare.status, StatusCode::OK);
    let empty = send(&app, head("/api/mode?", &cookie)).await;
    assert_eq!(empty.status, StatusCode::OK);
    for (name, path) in query_routes(&ids) {
        let declared = send(&app, head(&path, &cookie)).await;
        let read = send(&app, get(&path, Some(&cookie))).await;
        assert_eq!(declared.status, read.status, "{name} {path}");
        assert_ne!(declared.status, StatusCode::BAD_REQUEST, "{name} {path}");
    }
}

#[tokio::test]
async fn the_query_refusal_is_decided_by_request_method_and_path_before_the_method_is_matched_to_a_handler()
 {
    let (app, _store, cookie, _share) = signed_in_manager_app().await;
    let path = "/api/patients";
    let refused_get = send(&app, get(&format!("{path}?x=1"), Some(&cookie))).await;
    let refused_head = send(&app, head(&format!("{path}?x=1"), &cookie)).await;
    assert_eq!(refused_get.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused_get.json(), json!({ "error": "malformed_body" }));
    assert_eq!(refused_head.status, StatusCode::BAD_REQUEST);
    let plain_get = send(&app, get(path, Some(&cookie))).await;
    let plain_head = send(&app, head(path, &cookie)).await;
    assert_eq!(plain_get.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(plain_head.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn a_post_with_a_query_string_is_not_refused_for_it() {
    let (app, _store) = demo_app();
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/session?x=1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"user_id":"{DEMO_USER_ID}"}}"#)))
        .unwrap();
    assert_eq!(send(&app, request).await.status, StatusCode::OK);
}

const CLINICIAN_USER_ID: &str = "01JD0000000000000000000012";
const SCHEDULE_ONLY_USER: &str = "01JD0000000000000000000A10";
const SCHEDULE_ONLY_ROLE: &str = "01JD0000000000000000000A11";
const NO_LEDGER_USER: &str = "01JD0000000000000000000A20";
const NO_LEDGER_ROLE: &str = "01JD0000000000000000000A21";
const LEDGER_ONLY_USER: &str = "01JD0000000000000000000A30";
const LEDGER_ONLY_ROLE: &str = "01JD0000000000000000000A31";
const HOME_READER: &str = "01JD0000000000000000000A40";
const HOME_ROLE: &str = "01JD0000000000000000000A41";
const AWAY_READER: &str = "01JD0000000000000000000A50";
const AWAY_BOOK_ROLE: &str = "01JD0000000000000000000A51";
const AWAY_FIELD_ROLE: &str = "01JD0000000000000000000A52";
const SECOND_OFFICE: &str = "01JD00000000000000000000B1";
const MARISOL_BALANCE: i64 = 29_500;
const MARISOL_ALERTS: [&str; 4] = [
    "Penicillin · Rash",
    "Premed · Amoxicillin 2 g, 1 hour before",
    "Anticoagulant · Warfarin",
    "ASA II",
];

fn marisol(book: &Value) -> &Value {
    let cards: Vec<&Value> = book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|card| card["patient_name"] == "Marisol Vega" && card["chart_number"] == "C-1001")
        .collect();
    assert_eq!(cards.len(), 1);
    cards[0]
}

fn assert_null_field(card: &Value, field: &str) {
    assert!(card.get(field).is_some(), "{field} is present");
    assert!(card[field].is_null(), "{field} is null");
}

async fn birth_on_chart(store: &Store, chart_id: String) -> String {
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT person.birth_date FROM chart \
                     JOIN patient ON patient.id = chart.patient_id \
                     JOIN person ON person.id = patient.person_id \
                     WHERE chart.id = ?1",
                    [chart_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

fn insert_user(db: &Db, user_id: &str, name: &str) {
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, ?2)",
            [user_id, name],
        )
        .unwrap();
}

fn insert_role(
    db: &Db,
    user_id: &str,
    role_id: &str,
    office_id: Option<&str>,
    permissions: &[&str],
) {
    db.conn()
        .execute("INSERT INTO role (id, name) VALUES (?1, ?1)", [role_id])
        .unwrap();
    match office_id {
        Some(office_id) => {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?1, ?3, '2000-01-01')",
                    [role_id, user_id, office_id],
                )
                .unwrap();
        }
        None => {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?2, ?1, '2000-01-01')",
                    [role_id, user_id],
                )
                .unwrap();
        }
    }
    for permission in permissions {
        db.conn()
            .execute(
                "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                [role_id, *permission],
            )
            .unwrap();
    }
}

async fn reader(
    store: &Store,
    user_id: &'static str,
    role_id: &'static str,
    office_id: Option<&'static str>,
    permissions: &'static [&'static str],
) {
    store
        .call(move |db| {
            insert_user(db, user_id, user_id);
            insert_role(db, user_id, role_id, office_id, permissions);
        })
        .await
        .unwrap();
}

fn assert_received_lab(card: &Value) {
    assert_eq!(card["lab"]["stage"], "received");
    assert_eq!(card["lab"]["overdue"], false);
    assert_eq!(card["lab"]["due_on"], Value::Null);
    assert_eq!(card["lab"]["is_try_in"], false);
    assert_eq!(card["lab"]["lab_name"], "Dental Arts");
    assert_eq!(card["lab"]["lab_phone"], "312-555-0142");
    assert_eq!(card["lab"]["items_text"], "#20");
    assert_eq!(card["lab"]["allowed_actions"], json!([]));
    assert!(card["lab"]["lab_case_id"].as_str().is_some());
}

fn assert_marisol_identity(card: &Value, birth: &str) {
    assert_eq!(card["birth_date"], birth);
    assert_eq!(card["plan_name"], "PPO");
    assert_ne!(card["plan_name"], "Cigna");
    assert_ne!(card["plan_name"], "HMO");
}

#[tokio::test]
async fn day_book_card_carries_birth_plan_balance_lab_and_alerts_for_a_reader_who_holds_each_gate()
{
    let (app, store) = demo_app();
    let cookie = sign_in_user(&app, CLINICIAN_USER_ID).await;
    let today = today(&store).await;
    let book = send(&app, get(&day_book_path(&today), Some(&cookie)))
        .await
        .json();
    let card = marisol(&book);
    let birth = birth_on_chart(&store, card["chart_id"].as_str().unwrap().to_string()).await;
    assert_marisol_identity(card, &birth);
    assert_eq!(card["balance_cents"], MARISOL_BALANCE);
    assert_received_lab(card);
    assert_eq!(card["alerts"], json!(MARISOL_ALERTS));
    assert_eq!(card["medical_alert"], true);
}

#[tokio::test]
async fn day_book_birth_date_and_plan_name_are_null_without_patient_view() {
    let (app, store) = demo_app();
    reader(
        &store,
        SCHEDULE_ONLY_USER,
        SCHEDULE_ONLY_ROLE,
        None,
        &["schedule.view"],
    )
    .await;
    let cookie = sign_in_user(&app, SCHEDULE_ONLY_USER).await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    let card = marisol(&book);
    assert_null_field(card, "birth_date");
    assert_null_field(card, "plan_name");
    assert_null_field(card, "balance_cents");
    assert_eq!(card["alerts"], json!([]));
    assert_eq!(card["chart_number"], "C-1001");
    assert_received_lab(card);
    assert_eq!(card["medical_alert"], true);
}

#[tokio::test]
async fn day_book_balance_cents_is_null_without_money_view_ledger_while_birth_plan_and_alerts_stay()
{
    let (app, store) = demo_app();
    reader(
        &store,
        NO_LEDGER_USER,
        NO_LEDGER_ROLE,
        Some(DEMO_OFFICE_ID),
        &["schedule.view", "patient.view", "chart.view"],
    )
    .await;
    let cookie = sign_in_user(&app, NO_LEDGER_USER).await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    let card = marisol(&book);
    let birth = birth_on_chart(&store, card["chart_id"].as_str().unwrap().to_string()).await;
    assert_null_field(card, "balance_cents");
    assert_marisol_identity(card, &birth);
    assert_eq!(card["alerts"], json!(MARISOL_ALERTS));
    assert_received_lab(card);
}

#[tokio::test]
async fn day_book_balance_cents_is_the_ledger_balance_for_a_reader_without_patient_view() {
    let (app, store) = demo_app();
    reader(
        &store,
        LEDGER_ONLY_USER,
        LEDGER_ONLY_ROLE,
        Some(DEMO_OFFICE_ID),
        &["schedule.view", "money.view_ledger"],
    )
    .await;
    let cookie = sign_in_user(&app, LEDGER_ONLY_USER).await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    let card = marisol(&book);
    assert_eq!(card["balance_cents"], MARISOL_BALANCE);
    assert_null_field(card, "birth_date");
    assert_null_field(card, "plan_name");
    assert_eq!(card["alerts"], json!([]));
    assert_received_lab(card);
}

#[tokio::test]
async fn day_book_alerts_are_empty_without_chart_view_while_birth_plan_balance_and_lab_stay() {
    let (app, store) = demo_app();
    let cookie = sign_in_user(&app, DEMO_BILLING_USER_ID).await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    let card = marisol(&book);
    let birth = birth_on_chart(&store, card["chart_id"].as_str().unwrap().to_string()).await;
    assert_eq!(card["alerts"], json!([]));
    assert_eq!(card["medical_alert"], true);
    assert_marisol_identity(card, &birth);
    assert_eq!(card["balance_cents"], MARISOL_BALANCE);
    assert_received_lab(card);
}

#[tokio::test]
async fn day_book_forbidden_without_schedule_view_carries_no_birth_plan_balance_lab_or_alerts() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            insert_user(db, TECHNICIAN, "Technical Support");
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cookie = sign_in_user(&app, TECHNICIAN).await;
    let today = today(&store).await;
    let reply = send(&app, get(&day_book_path(&today), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let body = reply.json();
    assert_eq!(body, json!({ "error": "forbidden" }));
    for field in ["birth_date", "plan_name", "balance_cents", "lab", "alerts"] {
        assert!(body.get(field).is_none(), "{field}");
    }
}

#[tokio::test]
async fn day_book_hides_birth_plan_balance_and_alerts_when_those_gates_are_held_only_at_another_office()
 {
    let (app, store) = demo_app();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO office (id, practice_id, building_id, name) \
                     VALUES (?1, ?2, ?3, 'Lakeside')",
                    [SECOND_OFFICE, DEMO_PRACTICE_ID, DEMO_BUILDING_ID],
                )
                .unwrap();
            insert_user(db, HOME_READER, "Home reader");
            insert_role(
                db,
                HOME_READER,
                HOME_ROLE,
                Some(DEMO_OFFICE_ID),
                &[
                    "schedule.view",
                    "patient.view",
                    "money.view_ledger",
                    "chart.view",
                ],
            );
            insert_user(db, AWAY_READER, "Away reader");
            insert_role(
                db,
                AWAY_READER,
                AWAY_BOOK_ROLE,
                Some(DEMO_OFFICE_ID),
                &["schedule.view"],
            );
            insert_role(
                db,
                AWAY_READER,
                AWAY_FIELD_ROLE,
                Some(SECOND_OFFICE),
                &["patient.view", "money.view_ledger", "chart.view"],
            );
        })
        .await
        .unwrap();
    let today = today(&store).await;
    let home = send(
        &app,
        get(
            &day_book_path(&today),
            Some(&sign_in_user(&app, HOME_READER).await),
        ),
    )
    .await;
    assert_eq!(home.status, StatusCode::OK);
    let home_book = home.json();
    let home_card = marisol(&home_book);
    let birth = birth_on_chart(&store, home_card["chart_id"].as_str().unwrap().to_string()).await;
    assert_marisol_identity(home_card, &birth);
    assert_eq!(home_card["balance_cents"], MARISOL_BALANCE);
    assert_eq!(home_card["alerts"], json!(MARISOL_ALERTS));
    assert_received_lab(home_card);
    let away = send(
        &app,
        get(
            &day_book_path(&today),
            Some(&sign_in_user(&app, AWAY_READER).await),
        ),
    )
    .await;
    assert_eq!(away.status, StatusCode::OK);
    let away_book = away.json();
    let away_card = marisol(&away_book);
    assert_null_field(away_card, "birth_date");
    assert_null_field(away_card, "plan_name");
    assert_null_field(away_card, "balance_cents");
    assert_eq!(away_card["alerts"], json!([]));
    assert_eq!(away_card["medical_alert"], true);
    assert_eq!(away_card["chart_number"], "C-1001");
    assert_received_lab(away_card);
}

#[tokio::test]
async fn booking_history_route_returns_iso_dates_and_hygienist_name_or_nulls_and_checks_schedule_book()
 {
    let (app, store) = demo_app();
    let cookie = sign_in_user(&app, DEMO_USER_ID).await;
    let (odette_chart, perrin_chart, expected_visit, expected_radiograph) = store
        .call(|db| {
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            let chart_of = |number: &str| -> String {
                db.conn()
                    .query_row(
                        "SELECT chart.id FROM chart \
                         JOIN external_identifier ON external_identifier.target_id = chart.patient_id \
                         WHERE external_identifier.raw_value = ?1 AND chart.role = 'office'",
                        [number],
                        |row| row.get(0),
                    )
                    .unwrap()
            };
            let visit_on: String = db
                .conn()
                .query_row(
                    "SELECT substr(starts_local, 1, 10) FROM appointment \
                     WHERE chart_id = ?1 AND status = 'completed' \
                     ORDER BY starts_local DESC, id DESC LIMIT 1",
                    [chart_of("C-1019")],
                    |row| row.get(0),
                )
                .unwrap();
            let radiograph_on = date_text(
                today
                    .checked_sub_months(chrono::Months::new(29))
                    .unwrap_or(today),
            );
            (
                chart_of("C-1019"),
                chart_of("C-1020"),
                visit_on,
                radiograph_on,
            )
        })
        .await
        .unwrap();

    let filled = send(
        &app,
        get(
            &format!("/api/charts/{odette_chart}/booking-history?office_id={DEMO_OFFICE_ID}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(filled.status, StatusCode::OK);
    assert_eq!(
        filled.json(),
        json!({
            "last_visit_on": expected_visit,
            "last_hygienist": "Mei Tanaka, RDH",
            "last_radiograph_on": expected_radiograph,
        })
    );

    let empty = send(
        &app,
        get(
            &format!("/api/charts/{perrin_chart}/booking-history?office_id={DEMO_OFFICE_ID}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(
        empty.json(),
        json!({
            "last_visit_on": null,
            "last_hygienist": null,
            "last_radiograph_on": null,
        })
    );

    let billing = sign_in_user(&app, DEMO_BILLING_USER_ID).await;
    let denied = send(
        &app,
        get(
            &format!("/api/charts/{odette_chart}/booking-history?office_id={DEMO_OFFICE_ID}"),
            Some(&billing),
        ),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[test]
fn openapi_spec_covers_every_v1_route_and_error_mapper_status() {
    let spec: Value = serde_json::from_str(include_str!("../../../docs/api/v1/openapi.json"))
        .expect("docs/api/v1/openapi.json must be valid JSON");
    let paths = spec["paths"]
        .as_object()
        .expect("openapi.json must define paths");

    let mut documented_ops = BTreeSet::new();
    for (path, item) in paths {
        for (method, _) in item.as_object().expect("path item must be an object") {
            documented_ops.insert((method.to_ascii_uppercase(), path.clone()));
        }
    }

    let router = super::router_source::composed_router();
    let mut mounted_v1_ops = BTreeSet::new();
    for chunk in router.split(".route(").skip(1) {
        let Some(path) = chunk
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
        else {
            continue;
        };
        let Some(v1_path) = path.strip_prefix("/v1") else {
            continue;
        };
        let after_path = &chunk[chunk.find('"').unwrap() + path.len() + 2..];
        let end = after_path
            .find("\n        .route(")
            .unwrap_or(after_path.len());
        let handlers = &after_path[..end];
        for (method, marker) in [
            ("GET", "get("),
            ("POST", "post("),
            ("PUT", "put("),
            ("DELETE", "delete("),
            ("PATCH", "patch("),
        ] {
            if handlers.contains(marker) {
                mounted_v1_ops.insert((method.to_string(), v1_path.to_string()));
            }
        }
    }

    assert_eq!(
        documented_ops, mounted_v1_ops,
        "docs/api/v1/openapi.json paths/methods drifted from mounted /api/v1/* routes"
    );

    let v1_source = include_str!("../../src/app/v1.rs");
    let op_failure_body = v1_source
        .split_once("fn v1_op_failure(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let write_failure_body = v1_source
        .split_once("fn v1_write_failure(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;

    let mapper_statuses = |body: &str| -> BTreeSet<&'static str> {
        let mut codes = BTreeSet::new();
        if body.contains("ApiError::InvalidDate") || body.contains("ApiError::MalformedBody") {
            codes.insert("400");
        }
        if body.contains("ApiError::Unauthenticated") || body.contains("map_common_command_error") {
            codes.insert("401");
        }
        if body.contains("ApiError::Forbidden") || body.contains("map_common_command_error") {
            codes.insert("403");
        }
        if body.contains("ApiError::UnknownResource(") || body.contains("document_refusal") {
            codes.insert("404");
        }
        if body.contains("ApiError::Conflict(")
            || body.contains("refusal(")
            || body.contains("IdempotencyMapping::Conflict")
        {
            codes.insert("409");
        }
        codes
    };

    let op_statuses = mapper_statuses(op_failure_body);
    let write_statuses = mapper_statuses(write_failure_body);

    for (method, path) in &mounted_v1_ops {
        let op = &paths[path][&method.to_ascii_lowercase()];
        let responses = op["responses"]
            .as_object()
            .unwrap_or_else(|| panic!("{method} {path} missing responses"));
        let mut required: BTreeSet<&str> = BTreeSet::new();
        if method == "GET" {
            required.insert("200");
            required.insert("400");
        } else {
            required.insert("201");
            required.insert("400");
        }
        if path != "/openapi.json" {
            required.insert("401");
            required.insert("429");
        }
        if path == "/production" || path == "/appointments" && method == "GET" {
            required.extend(&op_statuses);
        }
        if path == "/integrations" {
            required.insert("403");
        }
        if method == "POST" {
            required.extend(&write_statuses);
        }
        for code in required {
            assert!(
                responses.contains_key(code),
                "docs/api/v1/openapi.json {method} {path} is missing response status {code}"
            );
        }
    }
}

#[tokio::test]
async fn openapi_spec_documents_live_400_and_404_responses_from_v1_endpoints() {
    let (app, store, _cookie, _share) = signed_in_manager_app().await;
    let today = store
        .call(|db| prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        .await
        .unwrap();
    let v1_token = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let req = prakari::commands::CommandRequest {
                user_id: &owner,
                idempotency_key: "openapi-live-probe-client",
                request_hash: "openapi-live-probe-hash",
            };
            let input = prakari::api_clients::NewApiClient {
                name: "OpenAPI Live Probe",
                office_id: None,
                acting_user_id: None,
                scopes: &[
                    "report.production",
                    "schedule.view",
                    "schedule.book",
                    "money.receive",
                    "chart.record",
                    "setup.office",
                ],
                rate_limit_per_minute: Some(120),
                sandbox: false,
            };
            prakari::api_clients::create_api_client(db, &req, &input)
                .unwrap()
                .token
                .unwrap()
        })
        .await
        .unwrap();

    let spec: Value = serde_json::from_str(include_str!("../../../docs/api/v1/openapi.json"))
        .expect("docs/api/v1/openapi.json must be valid JSON");
    let assert_documented = |method: &str, v1_path: &str, status: StatusCode| {
        let code = status.as_u16().to_string();
        assert!(
            spec["paths"][v1_path][method.to_ascii_lowercase()]["responses"]
                .as_object()
                .is_some_and(|map| map.contains_key(&code)),
            "live {method} /api/v1{v1_path} returned {code}, which is not documented in openapi.json"
        );
    };

    let bearer = format!("Bearer {v1_token}");
    let get_probe = |uri: String, authed: bool| {
        let mut builder = Request::builder().method(Method::GET).uri(uri);
        if authed {
            builder = builder.header(header::AUTHORIZATION, &bearer);
        }
        builder.body(Body::empty()).unwrap()
    };
    let post_probe = |uri: &str, body: &str| {
        Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::AUTHORIZATION, &bearer)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };

    for (v1_path, uri, authed, expected) in [
        (
            "/openapi.json",
            "/api/v1/openapi.json?x=1".to_string(),
            false,
            StatusCode::BAD_REQUEST,
        ),
        (
            "/sandbox/status",
            "/api/v1/sandbox/status?x=1".to_string(),
            true,
            StatusCode::BAD_REQUEST,
        ),
        (
            "/integrations",
            "/api/v1/integrations?x=1".to_string(),
            true,
            StatusCode::BAD_REQUEST,
        ),
        (
            "/production",
            format!("/api/v1/production?from={today}&to={today}&office_id=no-such-office"),
            true,
            StatusCode::NOT_FOUND,
        ),
        (
            "/appointments",
            format!("/api/v1/appointments?from={today}&to={today}&office_id=no-such-office"),
            true,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let reply = send(&app, get_probe(uri, authed)).await;
        assert_eq!(reply.status, expected, "GET {v1_path}");
        assert_documented("GET", v1_path, reply.status);
    }

    for (v1_path, uri, bad_body, not_found_body) in [
        (
            "/appointments",
            "/api/v1/appointments",
            "{}",
            json!({
                "idempotency_key": "probe-appt-404",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": "no-such-patient",
                "starts_local": format!("{today}T09:00:00"),
                "ends_local": format!("{today}T09:30:00"),
            })
            .to_string(),
        ),
        (
            "/payments",
            "/api/v1/payments",
            "{}",
            json!({
                "idempotency_key": "probe-pay-404",
                "patient_id": "no-such-patient",
                "tender": "cash",
                "amount_cents": 1000,
            })
            .to_string(),
        ),
        (
            "/imaging/ingest",
            "/api/v1/imaging/ingest",
            "{}",
            json!({
                "idempotency_key": "probe-img-404",
                "patient_id": "no-such-patient",
                "kind": "radiograph",
                "file_name": "bw.png",
                "content_base64": "AQID",
            })
            .to_string(),
        ),
    ] {
        let bad = send(&app, post_probe(uri, bad_body)).await;
        assert_eq!(bad.status, StatusCode::BAD_REQUEST, "POST {v1_path} 400");
        assert_documented("POST", v1_path, bad.status);

        let missing = send(&app, post_probe(uri, &not_found_body)).await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "POST {v1_path} 404");
        assert_documented("POST", v1_path, missing.status);
    }
}
