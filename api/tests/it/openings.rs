use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::schedule::{self, NewAppointment, ResourceSegment};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const DESK: &str = "01JA0000000000000000000010";
const TECHNICIAN: &str = "01JA0000000000000000000011";
const AMY: &str = "01JA0000000000000000000030";
const BEA: &str = "01JA0000000000000000000031";
const CHAIR: &str = "01JA0000000000000000000040";
const CROWN: &str = "01JA0000000000000000000201";
const MONDAY: &str = "2026-11-09";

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

struct Office {
    app: Router,
    store: Store,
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
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

fn clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 9, 7, 0, 0)
            .unwrap(),
    )
}

fn assign(db: &Db, user_id: &str, template_key: &str) {
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = ?2",
            (user_id, template_key),
        )
        .unwrap();
}

fn command(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn provider(db: &Db, id: &str, name: &str) {
    db.conn()
        .execute(
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, ?3)",
            (id, PRACTICE, name),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2026-01-01')",
            (id, OFFICE),
        )
        .unwrap();
    hours(db, Some(id), None);
}

fn hours(db: &Db, provider_id: Option<&str>, operatory_id: Option<&str>) {
    db.conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, provider_id, operatory_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, ?3, 1, '08:00', '17:00', '2026-01-01')",
            (OFFICE, provider_id, operatory_id),
        )
        .unwrap();
}

fn install(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
            [PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
            [BUILDING],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
            (OFFICE, PRACTICE, BUILDING),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Front Desk')",
            [DESK],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
            [TECHNICIAN],
        )
        .unwrap();
    assign(db, DESK, "fd");
    assign(db, TECHNICIAN, "it");
    provider(db, AMY, "Amy");
    provider(db, BEA, "Bea");
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair')",
            (CHAIR, OFFICE),
        )
        .unwrap();
    hours(db, None, Some(CHAIR));
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Crown', '#336699')",
            (CROWN, PRACTICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO schedule_zone \
             (office_id, operatory_id, appointment_type_id, weekday, start_time, end_time, \
              effective_from) \
             VALUES (?1, ?2, ?3, 1, '08:00', '17:00', '2026-01-01')",
            (OFFICE, CHAIR, CROWN),
        )
        .unwrap();
    let person_id = patients::create_person(
        db,
        &command("ada-person"),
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
        &command("ada-patient"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRACTICE,
            home_office_id: OFFICE,
        },
    )
    .unwrap();
    let starts = format!("{MONDAY}T09:00:00");
    let ends = format!("{MONDAY}T10:00:00");
    let visit = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| {
        Some(ResourceSegment {
            resource_id,
            range: visit,
        })
    };
    schedule::book_appointment(
        db,
        &command("booked"),
        &NewAppointment {
            patient_id: &patient_id,
            office_id: OFFICE,
            visit,
            operatory: segment(CHAIR),
            dentist: segment(AMY),
            hygienist: None,
            appointment_type_id: Some(CROWN),
        },
    )
    .unwrap();
}

async fn office() -> Office {
    let store = Store::spawn(Db::create_prakari_in_memory(clock()).unwrap());
    store.call(install).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office { app, store }
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

fn path(minutes: i64, provider_id: Option<&str>) -> String {
    let mut path = format!(
        "/api/openings?office_id={OFFICE}&date={MONDAY}&minutes={minutes}&appointment_type_id={CROWN}"
    );
    if let Some(provider_id) = provider_id {
        path.push_str("&provider_id=");
        path.push_str(provider_id);
    }
    path
}

fn gap(kind: &str, id: &str, starts: &str, ends: &str, matching: bool) -> Value {
    json!({
        "resource": { "kind": kind, "id": id },
        "starts_local": format!("{MONDAY}T{starts}:00"),
        "ends_local": format!("{MONDAY}T{ends}:00"),
        "in_matching_zone": matching,
    })
}

async fn read_audits(store: &Store, user_id: &str) -> Vec<(String, String, Option<String>)> {
    let user_id = user_id.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome, target_table, permission FROM audit_event \
                     WHERE user_id = ?1 AND action = 'find_openings' ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([&user_id], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn openings_without_schedule_view_are_forbidden_and_audited_denied() {
    let Office { app, store } = office().await;
    let cookie = cookie(&app, TECHNICIAN).await;
    let reply = send(&app, get(&path(30, None), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert_eq!(
        read_audits(&store, TECHNICIAN).await,
        vec![(
            "denied".to_string(),
            "office".to_string(),
            Some("schedule.view".to_string())
        )]
    );
}

#[tokio::test]
async fn missing_or_invalid_office_date_or_minutes_are_a_bad_request() {
    let Office { app, .. } = office().await;
    let cookie = cookie(&app, DESK).await;
    let paths = [
        format!("/api/openings?date={MONDAY}&minutes=30"),
        format!("/api/openings?office_id={OFFICE}&minutes=30"),
        format!("/api/openings?office_id={OFFICE}&date={MONDAY}"),
        format!("/api/openings?office_id=&date={MONDAY}&minutes=30"),
        format!("/api/openings?office_id={OFFICE}&date=11/09/2026&minutes=30"),
        format!("/api/openings?office_id={OFFICE}&date=2026-13-40&minutes=30"),
        format!("/api/openings?office_id={OFFICE}&date={MONDAY}&minutes=0"),
        format!("/api/openings?office_id={OFFICE}&date={MONDAY}&minutes=-15"),
        format!("/api/openings?office_id={OFFICE}&date={MONDAY}&minutes=abc"),
        "/api/openings".to_string(),
    ];
    for path in paths {
        let reply = send(&app, get(&path, Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(reply.json()["error"], "invalid_query", "{path}");
    }
}

#[tokio::test]
async fn thirty_sixty_and_ninety_minute_openings_are_local_gaps_around_a_booked_slot() {
    let Office { app, store } = office().await;
    let cookie = cookie(&app, DESK).await;
    let amy_hour = json!([
        gap("provider", AMY, "08:00", "09:00", false),
        gap("provider", AMY, "10:00", "17:00", false),
    ]);
    for minutes in [30, 60] {
        let reply = send(&app, get(&path(minutes, Some(AMY)), Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::OK, "{minutes}");
        assert_eq!(reply.json(), amy_hour, "{minutes}");
    }
    let reply = send(&app, get(&path(90, Some(AMY)), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([gap("provider", AMY, "10:00", "17:00", false)])
    );
    let reply = send(&app, get(&path(60, Some(BEA)), Some(&cookie))).await;
    assert_eq!(
        reply.json(),
        json!([gap("provider", BEA, "08:00", "17:00", false)])
    );
    let both = format!("{}&provider_id={BEA}", path(60, Some(AMY)));
    let reply = send(&app, get(&both, Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            gap("provider", AMY, "08:00", "09:00", false),
            gap("provider", BEA, "08:00", "17:00", false),
            gap("provider", AMY, "10:00", "17:00", false),
        ])
    );
    let reply = send(&app, get(&path(30, None), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            gap("operatory", CHAIR, "08:00", "09:00", true),
            gap("operatory", CHAIR, "10:00", "17:00", true),
            gap("provider", AMY, "08:00", "09:00", false),
            gap("provider", BEA, "08:00", "17:00", false),
            gap("provider", AMY, "10:00", "17:00", false),
        ])
    );
    let reads = read_audits(&store, DESK).await;
    assert!(
        reads
            .iter()
            .all(|row| row.0 == "success" && row.2.is_none())
    );
    assert_eq!(reads.len(), 6);
}

#[tokio::test]
async fn a_percent_encoded_provider_id_key_still_filters_by_provider() {
    let Office { app, .. } = office().await;
    let cookie = cookie(&app, DESK).await;
    let encoded = format!("{}&provider%5Fid={BEA}", path(60, Some(AMY)));
    let reply = send(&app, get(&encoded, Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            gap("provider", AMY, "08:00", "09:00", false),
            gap("provider", BEA, "08:00", "17:00", false),
            gap("provider", AMY, "10:00", "17:00", false),
        ])
    );
}

#[tokio::test]
async fn a_percent_sign_before_a_multibyte_character_in_provider_id_is_not_a_server_error() {
    let Office { app, .. } = office().await;
    let cookie = cookie(&app, DESK).await;
    let path = format!("{}&provider_id=%a\u{e9}", path(60, None));
    let reply = send(&app, get(&path, Some(&cookie))).await;
    assert_ne!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(reply.status, StatusCode::OK);
}
