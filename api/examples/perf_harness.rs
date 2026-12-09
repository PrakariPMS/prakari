use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use api::admin;
use api::app::{AppState, Mode, router};
use api::metrics;
use api::store::Store;
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::{Method, Request, StatusCode, header};
use hyper_util::rt::TokioIo;
use prakari::dates::{instant_text, local_datetime_text};
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_OFFICE_ID, DEMO_PRACTICE_ID};
use prakari::local_time;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

const OWNER_USER_ID: &str = "01JD0000000000000000000013";
const CLINICIAN_USER_ID: &str = "01JD0000000000000000000012";
const PERF_LOGIN: &str = "perf_clinician";
const PERF_PASSWORD: &str = "perf-harness-pass-1234";

const OFFICE_2_BUILDING_ID: &str = "01PFBLDG000000000000000002";
const OFFICE_2_ID: &str = "01PFOFFC000000000000000002";
const OFFICE_2_OPS: [(&str, &str); 4] = [
    ("01PFOPR2000000000000000001", "North Op 1"),
    ("01PFOPR2000000000000000002", "North Op 2"),
    ("01PFOPR2000000000000000003", "North Op 3"),
    ("01PFOPR2000000000000000004", "North Op 4"),
];
const OFFICE_2_PROVIDERS: [(&str, &str, &str); 2] = [
    ("01PFPRV2000000000000000001", "Dr. Samuel Ortiz", "dentist"),
    ("01PFPRV2000000000000000002", "Maya Patel, RDH", "hygienist"),
];

const FIRST_NAMES: [&str; 24] = [
    "Liam", "Olivia", "Noah", "Emma", "Mateo", "Sophia", "Lucas", "Amelia", "Henry", "Mia",
    "Daniel", "Harper", "Elijah", "Evelyn", "James", "Abigail", "Benjamin", "Camila", "Ethan",
    "Aria", "Samuel", "Elena", "David", "Nora",
];
const LAST_NAMES: [&str; 24] = [
    "Miller",
    "Garcia",
    "Anderson",
    "Martinez",
    "Johnson",
    "Robinson",
    "Clark",
    "Rodriguez",
    "Lewis",
    "Walker",
    "Young",
    "Allen",
    "King",
    "Wright",
    "Scott",
    "Torres",
    "Nguyen",
    "Hill",
    "Flores",
    "Green",
    "Adams",
    "Nelson",
    "Baker",
    "Hall",
];
const SEARCH_QUERIES: [&str; 8] = [
    "Garcia", "Miller", "Vega", "Nguyen", "Anderson", "Torres", "Robinson", "555010",
];
const PERIO_SITES: [&str; 6] = ["DB", "B", "MB", "DL", "L", "ML"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scale {
    Small,
    Medium,
    Large,
}

impl Scale {
    fn parse(text: &str) -> Result<Self, String> {
        match text {
            "small" => Ok(Scale::Small),
            "medium" => Ok(Scale::Medium),
            "large" => Ok(Scale::Large),
            other => Err(format!(
                "invalid --scale '{other}'; expected small, medium, or large"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Scale::Small => "small",
            Scale::Medium => "medium",
            Scale::Large => "large",
        }
    }

    fn spec(self) -> SeedSpec {
        match self {
            Scale::Small => SeedSpec {
                patients: 1_000,
                appointments: 10_000,
                journal_entries: 10_000,
                procedures: 5_000,
                receipts: 3_000,
                claims: 500,
                merged_pairs: 25,
            },
            Scale::Medium => SeedSpec {
                patients: 10_000,
                appointments: 100_000,
                journal_entries: 100_000,
                procedures: 50_000,
                receipts: 30_000,
                claims: 5_000,
                merged_pairs: 250,
            },
            Scale::Large => SeedSpec {
                patients: 50_000,
                appointments: 500_000,
                journal_entries: 500_000,
                procedures: 250_000,
                receipts: 150_000,
                claims: 25_000,
                merged_pairs: 1_000,
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SeedSpec {
    patients: usize,
    appointments: usize,
    journal_entries: usize,
    procedures: usize,
    receipts: usize,
    claims: usize,
    merged_pairs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplayMode {
    Baseline,
    Scoped,
}

impl ReplayMode {
    fn parse(text: &str) -> Result<Self, String> {
        match text {
            "baseline" => Ok(ReplayMode::Baseline),
            "scoped" => Ok(ReplayMode::Scoped),
            other => Err(format!(
                "invalid --mode '{other}'; expected baseline or scoped"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ReplayMode::Baseline => "baseline",
            ReplayMode::Scoped => "scoped",
        }
    }
}

#[derive(Debug)]
struct CliArgs {
    scale: Scale,
    db_path: Option<PathBuf>,
    mode: ReplayMode,
    probes: usize,
    seats: usize,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut args = env::args().skip(1);
    let mut scale = Scale::Large;
    let mut db_path = None;
    let mut mode = ReplayMode::Baseline;
    let mut probes = 60usize;
    let mut seats = 10usize;

    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--scale" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--scale requires small|medium|large".to_string())?;
                scale = Scale::parse(&value)?;
            }
            "--db" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--db requires a file path".to_string())?;
                db_path = Some(PathBuf::from(value));
            }
            "--mode" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--mode requires baseline|scoped".to_string())?;
                mode = ReplayMode::parse(&value)?;
            }
            "--probes" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--probes requires a positive integer".to_string())?;
                probes = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --probes '{value}'"))?;
                if probes == 0 {
                    return Err("--probes must be at least 1".to_string());
                }
            }
            "--seats" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--seats requires a non-negative integer".to_string())?;
                seats = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --seats '{value}'"))?;
            }
            "--help" | "-h" => {
                println!(
                    "usage: perf_harness [--scale small|medium|large] [--db <path>] [--mode baseline|scoped] [--probes <N>] [--seats <N>]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }

    Ok(CliArgs {
        scale,
        db_path,
        mode,
        probes,
        seats,
    })
}

fn bench_id(prefix: &str, seq: u64) -> String {
    debug_assert_eq!(prefix.len(), 4);
    format!("01PF{prefix}{seq:018}")
}

struct SeedCounts {
    patients: i64,
    appointments: i64,
    reservations: i64,
    journal_entries: i64,
    journal_lines: i64,
    procedures: i64,
    receipts: i64,
    claims: i64,
    merged_patients: i64,
}

fn read_seed_counts(db: &Db) -> Result<SeedCounts, String> {
    let count = |table: &str| -> Result<i64, String> {
        db.conn()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .map_err(|err| format!("count {table}: {err}"))
    };
    Ok(SeedCounts {
        patients: count("patient")?,
        appointments: count("appointment")?,
        reservations: count("resource_reservation")?,
        journal_entries: count("journal_entry")?,
        journal_lines: count("journal_line")?,
        procedures: count("procedure")?,
        receipts: count("receipt")?,
        claims: count("claim")?,
        merged_patients: count("patient_merge")?,
    })
}

fn seed_database(target_path: &Path, spec: SeedSpec) -> Result<Duration, String> {
    let started = Instant::now();
    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| format!("create parent dir: {err}"))?;
    }

    let staging_name = format!(
        "{}.seeding-{}.tmp",
        target_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("perf.sqlite"),
        std::process::id()
    );
    let staging_path = target_path.with_file_name(staging_name);
    let _ = fs::remove_file(&staging_path);

    let seed_result = (|| -> Result<(), String> {
        let db = Db::create_prakari_file(&staging_path, Clock::System)
            .map_err(|err| format!("create_prakari_file: {err}"))?;
        let conn = db.conn();
        conn.execute_batch(
            "PRAGMA synchronous = OFF;
             PRAGMA journal_mode = MEMORY;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -65536;",
        )
        .map_err(|err| format!("seed pragmas: {err}"))?;

        let today = local_time::today_in_zone(&db, demo::TIMEZONE)
            .map_err(|err| format!("today_in_zone: {err:?}"))?;
        demo::seed_demo(&db, today, &demo::EVERY_WEEKDAY)
            .map_err(|err| format!("seed_demo: {err:?}"))?;

        conn.execute(
            "UPDATE user SET login = ?1 WHERE id = ?2",
            [PERF_LOGIN, CLINICIAN_USER_ID],
        )
        .map_err(|err| format!("set perf login: {err}"))?;
        admin::set_password_as(&db, OWNER_USER_ID, CLINICIAN_USER_ID, PERF_PASSWORD)
            .map_err(|err| format!("set perf password: {err:?}"))?;

        seed_second_office(&db)?;
        bulk_seed_scale_data(&db, today, spec)?;

        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA journal_mode = DELETE;")
            .map_err(|err| format!("restore pragmas: {err}"))?;
        Ok(())
    })();

    if let Err(err) = seed_result {
        let _ = fs::remove_file(&staging_path);
        return Err(err);
    }

    fs::rename(&staging_path, target_path).map_err(|err| format!("rename seeded db: {err}"))?;
    Ok(started.elapsed())
}

fn seed_second_office(db: &Db) -> Result<(), String> {
    let conn = db.conn();
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|err| format!("begin office 2: {err}"))?;
    let res = (|| -> Result<(), String> {
        conn.execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '820 Northside Plaza', 'Chicago', 'IL', '60657', ?2)",
            [OFFICE_2_BUILDING_ID, demo::TIMEZONE],
        )
        .map_err(|err| format!("insert building 2: {err}"))?;
        conn.execute(
            "INSERT INTO office (id, practice_id, building_id, name, daily_production_goal_cents) \
             VALUES (?1, ?2, ?3, 'Northside', 850000)",
            [OFFICE_2_ID, DEMO_PRACTICE_ID, OFFICE_2_BUILDING_ID],
        )
        .map_err(|err| format!("insert office 2: {err}"))?;
        for (op_id, op_name) in OFFICE_2_OPS {
            conn.execute(
                "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, ?3)",
                [op_id, OFFICE_2_ID, op_name],
            )
            .map_err(|err| format!("insert office 2 operatory: {err}"))?;
        }
        for (prov_id, prov_name, prov_role) in OFFICE_2_PROVIDERS {
            conn.execute(
                "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, ?3, ?4)",
                [prov_id, DEMO_PRACTICE_ID, prov_name, prov_role],
            )
            .map_err(|err| format!("insert office 2 provider: {err}"))?;
            conn.execute(
                "INSERT INTO provider_office (provider_id, office_id, effective_from) \
                 VALUES (?1, ?2, '2020-01-01')",
                [prov_id, OFFICE_2_ID],
            )
            .map_err(|err| format!("insert office 2 provider_office: {err}"))?;
        }
        for weekday in 0..7i64 {
            conn.execute(
                "INSERT INTO availability_rule \
                 (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
                 VALUES (?1, ?2, '08:00', '17:00', '2020-01-01', 1)",
                (OFFICE_2_ID, weekday),
            )
            .map_err(|err| format!("insert office 2 availability: {err}"))?;
            for (prov_id, _, _) in OFFICE_2_PROVIDERS {
                conn.execute(
                    "INSERT INTO availability_rule \
                     (office_id, provider_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
                     VALUES (?1, ?2, ?3, '08:00', '17:00', '2020-01-01', 1)",
                    (OFFICE_2_ID, prov_id, weekday),
                )
                .map_err(|err| format!("insert office 2 provider availability: {err}"))?;
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => conn
            .execute_batch("COMMIT")
            .map_err(|err| format!("commit office 2: {err}")),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

fn bulk_seed_scale_data(db: &Db, today: NaiveDate, spec: SeedSpec) -> Result<(), String> {
    let conn = db.conn();

    let query_str = |sql: &str, param: &str| -> Result<String, String> {
        conn.query_row(sql, [param], |row| row.get(0))
            .map_err(|err| format!("query '{sql}': {err}"))
    };
    let ar_account_id = query_str(
        "SELECT id FROM account WHERE practice_id = ?1 AND role = 'accounts_receivable'",
        DEMO_PRACTICE_ID,
    )?;
    let prod_account_id = query_str(
        "SELECT id FROM account WHERE practice_id = ?1 AND role = 'production'",
        DEMO_PRACTICE_ID,
    )?;
    let undeposited_account_id = query_str(
        "SELECT id FROM account WHERE practice_id = ?1 AND role = 'undeposited_funds'",
        DEMO_PRACTICE_ID,
    )?;
    let seed_command_id: String = conn
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .map_err(|err| format!("query seed command: {err}"))?;
    let procedure_code_id: String = conn
        .query_row(
            "SELECT id FROM procedurecode WHERE code = 'D2392' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .or_else(|_| conn.query_row("SELECT id FROM procedurecode LIMIT 1", [], |row| row.get(0)))
        .map_err(|err| format!("query procedure code: {err}"))?;
    let (insurance_plan_id, carrier_id): (String, String) = conn
        .query_row(
            "SELECT id, carrier_id FROM insurance_plan LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|err| format!("query insurance plan: {err}"))?;

    let mut office1_ops: Vec<String> = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id FROM operatory WHERE office_id = ?1 ORDER BY id")
            .map_err(|err| format!("prep ops: {err}"))?;
        let rows = stmt
            .query_map([DEMO_OFFICE_ID], |row| row.get::<_, String>(0))
            .map_err(|err| format!("query ops: {err}"))?;
        for row in rows {
            office1_ops.push(row.map_err(|err| format!("read op: {err}"))?);
        }
    }
    let office2_ops: Vec<String> = OFFICE_2_OPS
        .iter()
        .map(|(id, _)| (*id).to_string())
        .collect();

    let mut office1_provs: Vec<(String, String)> = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT p.id, COALESCE(p.provider_role, 'dentist') \
                 FROM provider p \
                 JOIN provider_office po ON po.provider_id = p.id \
                 WHERE po.office_id = ?1 ORDER BY p.id",
            )
            .map_err(|err| format!("prep provs: {err}"))?;
        let rows = stmt
            .query_map([DEMO_OFFICE_ID], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|err| format!("query provs: {err}"))?;
        for row in rows {
            office1_provs.push(row.map_err(|err| format!("read prov: {err}"))?);
        }
    }
    let office2_provs: Vec<(String, String)> = OFFICE_2_PROVIDERS
        .iter()
        .map(|(id, _, role)| ((*id).to_string(), (*role).to_string()))
        .collect();

    let mut chart_event_pos: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(position), 0) FROM chart_event",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("max chart_event pos: {err}"))?;
    let mut allocation_pos: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(position), 0) FROM allocation",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("max allocation pos: {err}"))?;
    let mut merge_pos: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(position), 0) FROM patient_merge",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("max patient_merge pos: {err}"))?;

    let recall_from_str = today
        .checked_sub_days(Days::new(150))
        .unwrap_or(today)
        .format("%Y-%m-%d")
        .to_string();
    let recorded_at_str = instant_text(NaiveDateTime::new(
        today,
        NaiveTime::from_hms_opt(12, 0, 0).expect("valid noon"),
    ));
    let offices = [DEMO_OFFICE_ID, OFFICE_2_ID];

    // 1. Patients, persons, office charts, responsible parties, and merged pairs.
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|err| format!("begin patients: {err}"))?;
    {
        let mut ins_person = conn
            .prepare(
                "INSERT INTO person (id, first_name, last_name, birth_date, mobile_phone, email) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|err| format!("prep person: {err}"))?;
        let mut ins_patient = conn
            .prepare(
                "INSERT INTO patient \
                 (id, person_id, practice_id, home_office_id, provider_of_record_id, \
                  record_state, merged_into_patient_id, recall_interval_months, recall_kind, recall_from) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )
            .map_err(|err| format!("prep patient: {err}"))?;
        let mut ins_chart = conn
            .prepare(
                "INSERT INTO chart (id, patient_id, role, document_folder) \
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(|err| format!("prep chart: {err}"))?;
        let mut ins_resp = conn
            .prepare(
                "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                 VALUES (?1, ?2, ?3, '2020-01-01')",
            )
            .map_err(|err| format!("prep resp: {err}"))?;
        let mut ins_merge = conn
            .prepare(
                "INSERT INTO patient_merge \
                 (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, 'Duplicate registration', ?5, ?6)",
            )
            .map_err(|err| format!("prep merge: {err}"))?;

        let active_patients = spec.patients.saturating_sub(spec.merged_pairs);
        for i in 0..spec.patients {
            let seq = (i + 1) as u64;
            let person_id = bench_id("PERS", seq);
            let patient_id = bench_id("PATN", seq);
            let chart_id = bench_id("CHRT", seq);
            let resp_id = bench_id("RESP", seq);
            let first = FIRST_NAMES[i % FIRST_NAMES.len()];
            let last = LAST_NAMES[(i / FIRST_NAMES.len()) % LAST_NAMES.len()];
            let birth_year = 1950 + (i % 65);
            let birth_month = 1 + (i % 12);
            let birth_day = 1 + (i % 28);
            let birth_date = format!("{birth_year:04}-{birth_month:02}-{birth_day:02}");
            let phone = format!("312555{:04}", i % 10_000);
            let email = format!("patient{seq}@example.test");
            let office_idx = i % 2;
            let office_id = offices[office_idx];
            let provider_id = if office_idx == 0 {
                &office1_provs[i % office1_provs.len()].0
            } else {
                &office2_provs[i % office2_provs.len()].0
            };

            ins_person
                .execute((&person_id, first, last, &birth_date, &phone, &email))
                .map_err(|err| format!("insert person {i}: {err}"))?;

            let is_merged = i >= active_patients;
            if is_merged {
                let target_seq = ((i - active_patients) % active_patients.max(1) + 1) as u64;
                let target_patient_id = bench_id("PATN", target_seq);
                ins_patient
                    .execute((
                        &patient_id,
                        &person_id,
                        DEMO_PRACTICE_ID,
                        office_id,
                        provider_id.as_str(),
                        "merged",
                        Some(target_patient_id.as_str()),
                        Option::<i64>::None,
                        "prophy",
                        Option::<&str>::None,
                    ))
                    .map_err(|err| format!("insert merged patient {i}: {err}"))?;
                let folder = format!("patient-{seq}");
                ins_chart
                    .execute((&chart_id, &patient_id, "merged", &folder))
                    .map_err(|err| format!("insert merged chart {i}: {err}"))?;
                merge_pos += 1;
                let merge_id = bench_id("MERG", seq);
                ins_merge
                    .execute((
                        &merge_id,
                        merge_pos,
                        &patient_id,
                        &target_patient_id,
                        &recorded_at_str,
                        &seed_command_id,
                    ))
                    .map_err(|err| format!("insert patient_merge {i}: {err}"))?;
            } else {
                let recall_kind = if i % 5 == 0 {
                    "perio_maintenance"
                } else {
                    "prophy"
                };
                let recall_months: Option<i64> = if i % 4 != 0 { Some(6) } else { None };
                let recall_from = recall_months.map(|_| recall_from_str.as_str());
                ins_patient
                    .execute((
                        &patient_id,
                        &person_id,
                        DEMO_PRACTICE_ID,
                        office_id,
                        provider_id.as_str(),
                        "active",
                        Option::<&str>::None,
                        recall_months,
                        recall_kind,
                        recall_from,
                    ))
                    .map_err(|err| format!("insert active patient {i}: {err}"))?;
                let folder = format!("patient-{seq}");
                ins_chart
                    .execute((&chart_id, &patient_id, "office", &folder))
                    .map_err(|err| format!("insert office chart {i}: {err}"))?;
                ins_resp
                    .execute((&resp_id, &patient_id, &person_id))
                    .map_err(|err| format!("insert responsible_party {i}: {err}"))?;
            }
        }
    }
    conn.execute_batch("COMMIT")
        .map_err(|err| format!("commit patients: {err}"))?;

    let active_patients = spec.patients.saturating_sub(spec.merged_pairs).max(1);

    // 2. Procedures + chart events + active claims/claim_lines + coverages.
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|err| format!("begin procedures/claims: {err}"))?;
    {
        let mut ins_event = conn
            .prepare(
                "INSERT INTO chart_event \
                 (id, chart_id, stream_type, stream_id, stream_seq, position, type, \
                  schema_version, payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
                 VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, 1, '{}', ?7, ?8, ?9, 'sha256', NULL, '00')",
            )
            .map_err(|err| format!("prep chart_event: {err}"))?;
        let mut ins_proc = conn
            .prepare(
                "INSERT INTO procedure \
                 (id, chart_id, procedure_code_id, code_edition, service_date, provider_id, \
                  office_id, status, fee_cents, last_event_id) \
                 VALUES (?1, ?2, ?3, '2026', ?4, ?5, ?6, 'completed', ?7, ?8)",
            )
            .map_err(|err| format!("prep procedure: {err}"))?;
        let mut ins_cov = conn
            .prepare(
                "INSERT INTO coverage \
                 (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
                  member_id, group_number, ordinal, effective_from) \
                 VALUES (?1, ?2, ?3, ?4, 'self', ?5, 'GRP-1000', 'primary', '2020-01-01')",
            )
            .map_err(|err| format!("prep coverage: {err}"))?;
        let mut ins_claim = conn
            .prepare(
                "INSERT INTO claim \
                 (id, chart_id, coverage_id, insurance_plan_id, carrier_id, claim_kind, \
                  fee_cents, status, submitted_at, submission_method, last_event_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 'ffs', ?6, ?7, ?8, ?9, ?10)",
            )
            .map_err(|err| format!("prep claim: {err}"))?;
        let mut ins_claim_line = conn
            .prepare(
                "INSERT INTO claim_line \
                 (claim_id, line_number, procedure_id, procedure_code_id, code_edition, \
                  fee_cents, allowed_cents, expected_cents, expected_deductible_cents, last_event_id) \
                 VALUES (?1, 1, ?2, ?3, '2026', ?4, ?5, ?6, 0, ?7)",
            )
            .map_err(|err| format!("prep claim_line: {err}"))?;

        let coverage_count = spec.claims.min(active_patients);
        for i in 0..coverage_count {
            let seq = (i + 1) as u64;
            let cov_id = bench_id("COVG", seq);
            let chart_id = bench_id("CHRT", seq);
            let person_id = bench_id("PERS", seq);
            let member_id = format!("MEM-{seq:07}");
            ins_cov
                .execute((
                    &cov_id,
                    &chart_id,
                    &insurance_plan_id,
                    &person_id,
                    &member_id,
                ))
                .map_err(|err| format!("insert coverage {i}: {err}"))?;
        }

        for i in 0..spec.procedures {
            let seq = (i + 1) as u64;
            let pat_seq = (i % active_patients + 1) as u64;
            let chart_id = bench_id("CHRT", pat_seq);
            let proc_id = bench_id("PROC", seq);
            let ev_id = bench_id("PCEV", seq);
            let office_idx = (pat_seq as usize - 1) % 2;
            let office_id = offices[office_idx];
            let provider_id = if office_idx == 0 {
                &office1_provs[i % office1_provs.len()].0
            } else {
                &office2_provs[i % office2_provs.len()].0
            };
            let days_ago = (i % 720) as u64 + 1;
            let svc_date = today
                .checked_sub_days(Days::new(days_ago))
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string();
            let fee_cents = 15_000 + ((i % 10) as i64) * 2_500;

            chart_event_pos += 1;
            ins_event
                .execute((
                    &ev_id,
                    &chart_id,
                    "procedure",
                    &proc_id,
                    chart_event_pos,
                    "completed",
                    &recorded_at_str,
                    CLINICIAN_USER_ID,
                    &seed_command_id,
                ))
                .map_err(|err| format!("insert proc chart_event {i}: {err}"))?;
            ins_proc
                .execute((
                    &proc_id,
                    &chart_id,
                    &procedure_code_id,
                    &svc_date,
                    provider_id.as_str(),
                    office_id,
                    fee_cents,
                    &ev_id,
                ))
                .map_err(|err| format!("insert procedure {i}: {err}"))?;

            if i < spec.claims {
                let cov_seq = (i % coverage_count + 1) as u64;
                if cov_seq == pat_seq {
                    let claim_id = bench_id("CLAM", seq);
                    let claim_ev_id = bench_id("CLEV", seq);
                    let cov_id = bench_id("COVG", cov_seq);
                    let allowed_cents = fee_cents * 85 / 100;
                    let expected_cents = allowed_cents * 80 / 100;
                    let submitted = i % 3 != 0;
                    let status = if submitted { "submitted" } else { "created" };
                    let submitted_at = submitted.then_some(recorded_at_str.as_str());
                    let submission_method = submitted.then_some("electronic");
                    chart_event_pos += 1;
                    ins_event
                        .execute((
                            &claim_ev_id,
                            &chart_id,
                            "claim",
                            &claim_id,
                            chart_event_pos,
                            status,
                            &recorded_at_str,
                            CLINICIAN_USER_ID,
                            &seed_command_id,
                        ))
                        .map_err(|err| format!("insert claim chart_event {i}: {err}"))?;
                    ins_claim
                        .execute((
                            &claim_id,
                            &chart_id,
                            &cov_id,
                            &insurance_plan_id,
                            &carrier_id,
                            fee_cents,
                            status,
                            submitted_at,
                            submission_method,
                            &claim_ev_id,
                        ))
                        .map_err(|err| format!("insert claim {i}: {err}"))?;
                    ins_claim_line
                        .execute((
                            &claim_id,
                            &proc_id,
                            &procedure_code_id,
                            fee_cents,
                            allowed_cents,
                            expected_cents,
                            &claim_ev_id,
                        ))
                        .map_err(|err| format!("insert claim_line {i}: {err}"))?;
                }
            }
        }
    }
    conn.execute_batch("COMMIT")
        .map_err(|err| format!("commit procedures/claims: {err}"))?;

    // 3. Appointments + resource reservations (including realistic current-week density).
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|err| format!("begin appointments: {err}"))?;
    {
        let mut ins_appt = conn
            .prepare(
                "INSERT INTO appointment \
                 (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
                  start_utc_offset, end_utc_offset, status, confirmation, flow) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, '2025b', '-05:00', '-05:00', ?7, ?8, ?9)",
            )
            .map_err(|err| format!("prep appt: {err}"))?;
        let mut ins_res = conn
            .prepare(
                "INSERT INTO resource_reservation \
                 (appointment_id, office_id, role, operatory_id, provider_id, patient_id, \
                  starts_at, ends_at, released_at, created_command_id, released_command_id, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'seed')",
            )
            .map_err(|err| format!("prep res: {err}"))?;

        // Seed 6 days starting at `today` (24 scheduled + 2 no-shows per office per day).
        let mut appt_seq: u64 = 0;
        for day_offset in 0..6u64 {
            let day = today
                .checked_add_days(Days::new(day_offset))
                .unwrap_or(today);
            for (office_idx, &office_id) in offices.iter().enumerate() {
                let ops = if office_idx == 0 {
                    &office1_ops
                } else {
                    &office2_ops
                };
                let provs = if office_idx == 0 {
                    &office1_provs
                } else {
                    &office2_provs
                };
                for slot in 0..24usize {
                    if appt_seq as usize >= spec.appointments {
                        break;
                    }
                    appt_seq += 1;
                    let pat_seq = ((appt_seq as usize * 7) % active_patients + 1) as u64;
                    let appt_id = bench_id("APPT", appt_seq);
                    let chart_id = bench_id("CHRT", pat_seq);
                    let patient_id = bench_id("PATN", pat_seq);
                    let op_id = &ops[slot % ops.len()];
                    let (prov_id, prov_role) = &provs[slot % provs.len()];
                    let hour = 8 + (slot / 4) as u32;
                    let minute = ((slot % 4) * 15) as u32;
                    let start_time =
                        NaiveTime::from_hms_opt(hour, minute, 0).expect("valid start time");
                    let end_time =
                        NaiveTime::from_hms_opt(hour, minute + 30, 0).unwrap_or_else(|| {
                            NaiveTime::from_hms_opt(hour + 1, (minute + 30) % 60, 0)
                                .expect("valid end time")
                        });
                    let start_dt = NaiveDateTime::new(day, start_time);
                    let end_dt = NaiveDateTime::new(day, end_time);
                    let starts_local = local_datetime_text(start_dt);
                    let ends_local = local_datetime_text(end_dt);
                    let starts_utc = instant_text(
                        start_dt
                            .checked_add_signed(chrono::TimeDelta::hours(6))
                            .expect("utc start"),
                    );
                    let ends_utc = instant_text(
                        end_dt
                            .checked_add_signed(chrono::TimeDelta::hours(6))
                            .expect("utc end"),
                    );
                    let is_no_show = slot >= 22;
                    let status = if is_no_show { "no-show" } else { "scheduled" };
                    let confirmation = if slot % 2 == 0 {
                        "confirmed"
                    } else {
                        "unconfirmed"
                    };
                    let flow = if day_offset == 0 && slot < 4 {
                        "arrived"
                    } else {
                        "none"
                    };

                    ins_appt
                        .execute((
                            &appt_id,
                            &chart_id,
                            office_id,
                            &starts_local,
                            &ends_local,
                            demo::TIMEZONE,
                            status,
                            confirmation,
                            flow,
                        ))
                        .map_err(|err| format!("insert week appt {appt_seq}: {err}"))?;

                    let released_at = is_no_show.then_some(recorded_at_str.as_str());
                    let released_cmd = is_no_show.then_some(seed_command_id.as_str());
                    ins_res
                        .execute((
                            &appt_id,
                            office_id,
                            "operatory",
                            Some(op_id.as_str()),
                            Option::<&str>::None,
                            Option::<&str>::None,
                            &starts_utc,
                            &ends_utc,
                            released_at,
                            &seed_command_id,
                            released_cmd,
                        ))
                        .map_err(|err| format!("insert week op res {appt_seq}: {err}"))?;
                    ins_res
                        .execute((
                            &appt_id,
                            office_id,
                            prov_role.as_str(),
                            Option::<&str>::None,
                            Some(prov_id.as_str()),
                            Option::<&str>::None,
                            &starts_utc,
                            &ends_utc,
                            released_at,
                            &seed_command_id,
                            released_cmd,
                        ))
                        .map_err(|err| format!("insert week prov res {appt_seq}: {err}"))?;
                    ins_res
                        .execute((
                            &appt_id,
                            office_id,
                            "patient",
                            Option::<&str>::None,
                            Option::<&str>::None,
                            Some(patient_id.as_str()),
                            &starts_utc,
                            &ends_utc,
                            released_at,
                            &seed_command_id,
                            released_cmd,
                        ))
                        .map_err(|err| format!("insert week pat res {appt_seq}: {err}"))?;
                }
            }
        }

        // Seed remaining historical appointments spread across the past ~10 years.
        let base_day = today.checked_sub_days(Days::new(10)).unwrap_or(today);
        let remaining = spec.appointments.saturating_sub(appt_seq as usize);
        for i in 0..remaining {
            appt_seq += 1;
            let pat_seq = (i % active_patients + 1) as u64;
            let office_idx = i % 2;
            let office_id = offices[office_idx];
            let ops = if office_idx == 0 {
                &office1_ops
            } else {
                &office2_ops
            };
            let provs = if office_idx == 0 {
                &office1_provs
            } else {
                &office2_provs
            };
            let op_id = &ops[(i / 2) % ops.len()];
            let (prov_id, prov_role) = &provs[(i / 2) % provs.len()];

            let days_back = (i / 128) as u64 + 1;
            let day = base_day
                .checked_sub_days(Days::new(days_back % 3600 + 1))
                .unwrap_or(base_day);
            let slot = i % 16;
            let hour = 8 + (slot / 2) as u32;
            let minute = ((slot % 2) * 30) as u32;
            let start_time = NaiveTime::from_hms_opt(hour, minute, 0).expect("valid time");
            let end_time = NaiveTime::from_hms_opt(hour, minute + 25, 0).expect("valid time");
            let start_dt = NaiveDateTime::new(day, start_time);
            let end_dt = NaiveDateTime::new(day, end_time);
            let starts_local = local_datetime_text(start_dt);
            let ends_local = local_datetime_text(end_dt);
            let starts_utc = instant_text(
                start_dt
                    .checked_add_signed(chrono::TimeDelta::hours(6))
                    .expect("hist utc start"),
            );
            let ends_utc = instant_text(
                end_dt
                    .checked_add_signed(chrono::TimeDelta::hours(6))
                    .expect("hist utc end"),
            );
            let status = match i % 20 {
                0 => "cancelled",
                1 => "no-show",
                _ => "completed",
            };
            let released = status != "completed";
            let released_at = released.then_some(recorded_at_str.as_str());
            let released_cmd = released.then_some(seed_command_id.as_str());

            let appt_id = bench_id("APPT", appt_seq);
            let chart_id = bench_id("CHRT", pat_seq);
            ins_appt
                .execute((
                    &appt_id,
                    &chart_id,
                    office_id,
                    &starts_local,
                    &ends_local,
                    demo::TIMEZONE,
                    status,
                    "confirmed",
                    if status == "completed" {
                        "checked out"
                    } else {
                        "none"
                    },
                ))
                .map_err(|err| format!("insert hist appt {appt_seq}: {err}"))?;
            ins_res
                .execute((
                    &appt_id,
                    office_id,
                    "operatory",
                    Some(op_id.as_str()),
                    Option::<&str>::None,
                    Option::<&str>::None,
                    &starts_utc,
                    &ends_utc,
                    released_at,
                    &seed_command_id,
                    released_cmd,
                ))
                .map_err(|err| format!("insert hist op res {appt_seq}: {err}"))?;
            ins_res
                .execute((
                    &appt_id,
                    office_id,
                    prov_role.as_str(),
                    Option::<&str>::None,
                    Some(prov_id.as_str()),
                    Option::<&str>::None,
                    &starts_utc,
                    &ends_utc,
                    released_at,
                    &seed_command_id,
                    released_cmd,
                ))
                .map_err(|err| format!("insert hist prov res {appt_seq}: {err}"))?;
        }
    }
    conn.execute_batch("COMMIT")
        .map_err(|err| format!("commit appointments: {err}"))?;

    // 4. Balanced journal entries & lines + receipts & allocations.
    let charge_entries = spec.journal_entries.saturating_sub(spec.receipts);
    let receipt_entries = spec.journal_entries.min(spec.receipts);
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|err| format!("begin journal: {err}"))?;
    {
        let mut ins_entry = conn
            .prepare(
                "INSERT INTO journal_entry \
                 (id, practice_id, occurred_on, entered_at, entered_by, state, line_count, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 'standing', 2, ?6)",
            )
            .map_err(|err| format!("prep journal_entry: {err}"))?;
        let mut ins_line = conn
            .prepare(
                "INSERT INTO journal_line \
                 (entry_id, account_id, office_id, chart_id, procedure_id, provider_id, \
                  responsible_person_id, debit_cents, credit_cents) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(|err| format!("prep journal_line: {err}"))?;
        let mut ins_receipt = conn
            .prepare(
                "INSERT INTO receipt \
                 (id, office_id, payer_kind, payer_person_id, method, amount_cents, received_at, command_id) \
                 VALUES (?1, ?2, 'person', ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|err| format!("prep receipt: {err}"))?;
        let mut ins_alloc = conn
            .prepare(
                "INSERT INTO allocation \
                 (id, position, receipt_id, procedure_id, amount_cents, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|err| format!("prep allocation: {err}"))?;

        let mut entry_seq: u64 = 0;
        for i in 0..charge_entries {
            entry_seq += 1;
            let pat_seq = (i % active_patients + 1) as u64;
            let proc_seq = if spec.procedures > 0 {
                Some((i % spec.procedures + 1) as u64)
            } else {
                None
            };
            let office_idx = (pat_seq as usize - 1) % 2;
            let office_id = offices[office_idx];
            let provider_id = if office_idx == 0 {
                &office1_provs[i % office1_provs.len()].0
            } else {
                &office2_provs[i % office2_provs.len()].0
            };
            let entry_id = bench_id("JENT", entry_seq);
            let chart_id = bench_id("CHRT", pat_seq);
            let person_id = bench_id("PERS", pat_seq);
            let proc_id = proc_seq.map(|s| bench_id("PROC", s));
            let occurred_on = today
                .checked_sub_days(Days::new((i % 720) as u64 + 1))
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string();
            let amount_cents = 15_000 + ((i % 10) as i64) * 2_500;

            ins_entry
                .execute((
                    &entry_id,
                    DEMO_PRACTICE_ID,
                    &occurred_on,
                    &recorded_at_str,
                    CLINICIAN_USER_ID,
                    &seed_command_id,
                ))
                .map_err(|err| format!("insert charge entry {i}: {err}"))?;
            ins_line
                .execute((
                    &entry_id,
                    &ar_account_id,
                    office_id,
                    Some(chart_id.as_str()),
                    proc_id.as_deref(),
                    Some(provider_id.as_str()),
                    Some(person_id.as_str()),
                    amount_cents,
                    0i64,
                ))
                .map_err(|err| format!("insert charge debit {i}: {err}"))?;
            ins_line
                .execute((
                    &entry_id,
                    &prod_account_id,
                    office_id,
                    Some(chart_id.as_str()),
                    proc_id.as_deref(),
                    Some(provider_id.as_str()),
                    Option::<&str>::None,
                    0i64,
                    amount_cents,
                ))
                .map_err(|err| format!("insert charge credit {i}: {err}"))?;
        }

        let methods = ["card", "cash", "check"];
        for i in 0..receipt_entries {
            entry_seq += 1;
            let pat_seq = (i % active_patients + 1) as u64;
            let office_idx = (pat_seq as usize - 1) % 2;
            let office_id = offices[office_idx];
            let entry_id = bench_id("JENT", entry_seq);
            let rcpt_id = bench_id("RCPT", (i + 1) as u64);
            let chart_id = bench_id("CHRT", pat_seq);
            let person_id = bench_id("PERS", pat_seq);
            let occurred_on = today
                .checked_sub_days(Days::new((i % 720) as u64 + 1))
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string();
            let pay_cents = 10_000 + ((i % 5) as i64) * 1_500;

            ins_receipt
                .execute((
                    &rcpt_id,
                    office_id,
                    &person_id,
                    methods[i % methods.len()],
                    pay_cents,
                    &recorded_at_str,
                    &seed_command_id,
                ))
                .map_err(|err| format!("insert receipt {i}: {err}"))?;

            if spec.procedures > 0 {
                allocation_pos += 1;
                let alloc_id = bench_id("ALLC", (i + 1) as u64);
                let proc_id = bench_id("PROC", (i % spec.procedures + 1) as u64);
                ins_alloc
                    .execute((
                        &alloc_id,
                        allocation_pos,
                        &rcpt_id,
                        &proc_id,
                        pay_cents,
                        &seed_command_id,
                    ))
                    .map_err(|err| format!("insert allocation {i}: {err}"))?;
            }

            ins_entry
                .execute((
                    &entry_id,
                    DEMO_PRACTICE_ID,
                    &occurred_on,
                    &recorded_at_str,
                    CLINICIAN_USER_ID,
                    &seed_command_id,
                ))
                .map_err(|err| format!("insert receipt entry {i}: {err}"))?;
            ins_line
                .execute((
                    &entry_id,
                    &undeposited_account_id,
                    office_id,
                    Some(chart_id.as_str()),
                    Option::<&str>::None,
                    Option::<&str>::None,
                    Some(person_id.as_str()),
                    pay_cents,
                    0i64,
                ))
                .map_err(|err| format!("insert receipt debit {i}: {err}"))?;
            ins_line
                .execute((
                    &entry_id,
                    &ar_account_id,
                    office_id,
                    Some(chart_id.as_str()),
                    Option::<&str>::None,
                    Option::<&str>::None,
                    Some(person_id.as_str()),
                    0i64,
                    pay_cents,
                ))
                .map_err(|err| format!("insert receipt credit {i}: {err}"))?;
        }
    }
    conn.execute_batch("COMMIT")
        .map_err(|err| format!("commit journal: {err}"))?;

    Ok(())
}

struct KeepAliveClient {
    addr: SocketAddr,
    sender: Option<http1::SendRequest<Full<Bytes>>>,
    cookie: Option<String>,
}

impl KeepAliveClient {
    fn new(addr: SocketAddr, cookie: Option<String>) -> Self {
        Self {
            addr,
            sender: None,
            cookie,
        }
    }

    async fn connect(&mut self) -> Result<(), String> {
        let stream = TcpStream::connect(self.addr)
            .await
            .map_err(|err| format!("connect {}: {err}", self.addr))?;
        let _ = stream.set_nodelay(true);
        let (sender, conn) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|err| format!("http1 handshake: {err}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        self.sender = Some(sender);
        Ok(())
    }

    async fn send(
        &mut self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(StatusCode, Option<String>, Vec<u8>), String> {
        for attempt in 0..2 {
            if self.sender.is_none() {
                self.connect().await?;
            }
            let sender = self.sender.as_mut().expect("connected sender");
            if sender.ready().await.is_err() {
                self.sender = None;
                if attempt == 0 {
                    continue;
                }
                return Err(format!("connection not ready for {method} {path}"));
            }
            let mut builder = Request::builder()
                .method(method.clone())
                .uri(path)
                .header(header::HOST, self.addr.to_string())
                .header(header::CONNECTION, "keep-alive");
            if let Some(cookie) = &self.cookie {
                builder = builder.header(header::COOKIE, cookie);
            }
            let payload = match &body {
                Some(bytes) => {
                    builder = builder.header(header::CONTENT_TYPE, "application/json");
                    Full::new(Bytes::copy_from_slice(bytes))
                }
                None => Full::new(Bytes::new()),
            };
            let request = builder
                .body(payload)
                .map_err(|err| format!("build request {method} {path}: {err}"))?;
            match sender.send_request(request).await {
                Ok(response) => {
                    let status = response.status();
                    let set_cookie = response
                        .headers()
                        .get(header::SET_COOKIE)
                        .and_then(|value| value.to_str().ok())
                        .map(|text| text.split(';').next().unwrap_or(text).trim().to_string());
                    let bytes = response
                        .into_body()
                        .collect()
                        .await
                        .map_err(|err| format!("read body {method} {path}: {err}"))?
                        .to_bytes()
                        .to_vec();
                    return Ok((status, set_cookie, bytes));
                }
                Err(err) => {
                    self.sender = None;
                    if attempt == 0 {
                        continue;
                    }
                    return Err(format!("send {method} {path}: {err}"));
                }
            }
        }
        Err(format!("exhausted retries for {method} {path}"))
    }
}

struct ClientPool {
    clients: Vec<Arc<Mutex<KeepAliveClient>>>,
    next: AtomicU64,
    total_requests: Arc<AtomicU64>,
}

impl ClientPool {
    fn new(addr: SocketAddr, cookie: String, size: usize, total_requests: Arc<AtomicU64>) -> Self {
        let clients = (0..size.max(1))
            .map(|_| Arc::new(Mutex::new(KeepAliveClient::new(addr, Some(cookie.clone())))))
            .collect();
        Self {
            clients,
            next: AtomicU64::new(0),
            total_requests,
        }
    }

    async fn get_json(&self, path: &str) -> Result<Value, String> {
        let idx = self.next.fetch_add(1, Ordering::Relaxed) as usize % self.clients.len();
        let mut client = self.clients[idx].lock().await;
        let (status, _, bytes) = client.send(Method::GET, path, None).await?;
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            return Err(format!("GET {path} failed with {status}: {text}"));
        }
        serde_json::from_slice(&bytes).map_err(|err| format!("parse JSON from GET {path}: {err}"))
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value, String> {
        let idx = self.next.fetch_add(1, Ordering::Relaxed) as usize % self.clients.len();
        let bytes =
            serde_json::to_vec(body).map_err(|err| format!("serialize POST {path}: {err}"))?;
        let mut client = self.clients[idx].lock().await;
        let (status, _, resp) = client.send(Method::POST, path, Some(bytes)).await?;
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        if !status.is_success() {
            let text = String::from_utf8_lossy(&resp);
            return Err(format!("POST {path} failed with {status}: {text}"));
        }
        serde_json::from_slice(&resp).map_err(|err| format!("parse JSON from POST {path}: {err}"))
    }
}

async fn parallel_gets(pool: &Arc<ClientPool>, paths: Vec<String>) -> Result<Vec<Value>, String> {
    let mut set = JoinSet::new();
    for (idx, path) in paths.into_iter().enumerate() {
        let pool = Arc::clone(pool);
        set.spawn(async move {
            let value = pool.get_json(&path).await?;
            Ok::<(usize, Value), String>((idx, value))
        });
    }
    let mut ordered: Vec<(usize, Value)> = Vec::new();
    while let Some(joined) = set.join_next().await {
        let pair = joined.map_err(|err| format!("task join error: {err}"))??;
        ordered.push(pair);
    }
    ordered.sort_by_key(|(idx, _)| *idx);
    Ok(ordered.into_iter().map(|(_, value)| value).collect())
}

#[derive(Default)]
struct LatencyStats {
    samples_us: Vec<u64>,
}

impl LatencyStats {
    fn record(&mut self, elapsed: Duration) {
        self.samples_us.push(elapsed.as_micros() as u64);
    }

    fn merge(&mut self, other: LatencyStats) {
        self.samples_us.extend(other.samples_us);
    }

    fn summary(&self) -> (usize, f64, f64, f64, f64) {
        if self.samples_us.is_empty() {
            return (0, 0.0, 0.0, 0.0, 0.0);
        }
        let mut sorted = self.samples_us.clone();
        sorted.sort_unstable();
        let pct = |num: usize, den: usize| -> f64 {
            let idx = ((sorted.len() - 1) * num) / den;
            sorted[idx] as f64 / 1_000.0
        };
        let max_ms = *sorted.last().unwrap_or(&0) as f64 / 1_000.0;
        (
            sorted.len(),
            pct(50, 100),
            pct(95, 100),
            pct(99, 100),
            max_ms,
        )
    }
}

struct SeatStats {
    day_book: LatencyStats,
    week_view: LatencyStats,
    people_search: LatencyStats,
    chart_summary: LatencyStats,
}

impl SeatStats {
    fn new() -> Self {
        Self {
            day_book: LatencyStats::default(),
            week_view: LatencyStats::default(),
            people_search: LatencyStats::default(),
            chart_summary: LatencyStats::default(),
        }
    }

    fn merge(&mut self, other: SeatStats) {
        self.day_book.merge(other.day_book);
        self.week_view.merge(other.week_view);
        self.people_search.merge(other.people_search);
        self.chart_summary.merge(other.chart_summary);
    }
}

async fn sign_in(addr: SocketAddr) -> Result<String, String> {
    let mut client = KeepAliveClient::new(addr, None);
    let body = serde_json::to_vec(&json!({
        "login": PERF_LOGIN,
        "password": PERF_PASSWORD,
    }))
    .map_err(|err| format!("serialize sign-in: {err}"))?;
    let (status, set_cookie, resp) = client
        .send(Method::POST, "/api/session", Some(body))
        .await?;
    if !status.is_success() {
        return Err(format!(
            "POST /api/session failed with {status}: {}",
            String::from_utf8_lossy(&resp)
        ));
    }
    set_cookie.ok_or_else(|| "POST /api/session did not return Set-Cookie".to_string())
}

async fn ensure_open_perio_exam(
    pool: &Arc<ClientPool>,
    chart_id: &str,
    today_str: &str,
    run_nonce: u64,
) -> Result<(String, i64, Vec<u8>), String> {
    let exams_path = format!("/api/charts/{chart_id}/perio/exams?on={today_str}");
    let exams = pool.get_json(&exams_path).await?;
    let find_writable_exam = |exams: &Value| -> Option<String> {
        exams.as_array().and_then(|rows| {
            rows.iter().find_map(|row| {
                let exam_on = row.get("exam_on")?.as_str()?;
                let takes_readings = row.get("takes_readings")?.as_bool()?;
                let id = row.get("id")?.as_str()?;
                (exam_on == today_str && takes_readings).then(|| id.to_string())
            })
        })
    };
    let existing_open = find_writable_exam(&exams);

    let exam_id = match existing_open {
        Some(id) => id,
        None => {
            let cmd_path = format!("/api/charts/{chart_id}/commands");
            let body = json!({
                "idempotency_key": format!("perf-init-{run_nonce}"),
                "commands": [
                    {
                        "command": "record_perio_readings",
                        "input": {
                            "chart_id": chart_id,
                            "exam_on": today_str,
                            "entries": [
                                {
                                    "teeth": { "first": 2, "last": 2 },
                                    "sites": ["DB"],
                                    "depth_mm": 3,
                                    "bleeding": false
                                }
                            ]
                        }
                    }
                ]
            });
            let _ = pool.post_json(&cmd_path, &body).await?;
            let exams_after = pool.get_json(&exams_path).await?;
            find_writable_exam(&exams_after)
                .ok_or_else(|| "could not locate newly created open perio exam".to_string())?
        }
    };

    let detail_path = format!("/api/charts/{chart_id}/perio/exams/{exam_id}");
    let detail = pool.get_json(&detail_path).await?;
    let revision = detail
        .get("revision")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing revision on perio exam".to_string())?;
    let absent: Vec<u8> = detail
        .get("absent_teeth")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default();
    let present_teeth: Vec<u8> = (1..=32u8).filter(|tooth| !absent.contains(tooth)).collect();
    if present_teeth.is_empty() {
        return Err("target perio chart has no present teeth".to_string());
    }
    Ok((exam_id, revision, present_teeth))
}

async fn run_baseline_chart_reload(
    pool: &Arc<ClientPool>,
    chart_id: &str,
    exam_id: &str,
    today_str: &str,
    offices: &[String],
) -> Result<i64, String> {
    // Round 1: 14 parallel GETs matching Chart.svelte:638-653.
    let round1_paths = vec![
        format!("/api/charts/{chart_id}/stops"),
        format!("/api/charts/{chart_id}/plan-version"),
        format!("/api/charts/{chart_id}/entries"),
        format!("/api/charts/{chart_id}/procedure-codes"),
        format!("/api/charts/{chart_id}/planned-items"),
        "/api/offices".to_string(),
        "/api/session".to_string(),
        format!("/api/charts/{chart_id}/today-visit"),
        format!("/api/charts/{chart_id}/header"),
        format!("/api/charts/{chart_id}/notes"),
        format!("/api/charts/{chart_id}/history"),
        format!("/api/charts/{chart_id}/prescriptions"),
        format!("/api/charts/{chart_id}/summary"),
        format!("/api/charts/{chart_id}/documents"),
    ];
    let round1 = parallel_gets(pool, round1_paths).await?;
    let plan_version_id = round1[1]
        .get("version_id")
        .and_then(Value::as_str)
        .map(str::to_string);

    // Round 2: chart state + perio exams + permissions per office (Chart.svelte:661-668).
    let state_path = match plan_version_id {
        Some(ver) => {
            format!("/api/charts/{chart_id}/state?plan_version_id={ver}&plan_view=current")
        }
        None => format!("/api/charts/{chart_id}/state"),
    };
    let mut round2_paths = vec![
        state_path,
        format!("/api/charts/{chart_id}/perio/exams?on={today_str}"),
    ];
    for office_id in offices {
        round2_paths.push(format!("/api/permissions?office_id={office_id}"));
    }
    let _ = parallel_gets(pool, round2_paths).await?;

    // Round 3: active perio exam detail (Chart.svelte:674-678).
    let exam_path = format!("/api/charts/{chart_id}/perio/exams/{exam_id}");
    let exam_detail = pool.get_json(&exam_path).await?;
    let revision = exam_detail
        .get("revision")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing revision on reloaded perio exam".to_string())?;

    // Round 4: perio thresholds (Chart.svelte:700).
    let _ = pool.get_json("/api/practice/perio-thresholds").await?;
    Ok(revision)
}

async fn run_scoped_perio_reload(
    pool: &Arc<ClientPool>,
    chart_id: &str,
    exam_id: &str,
) -> Result<i64, String> {
    let exam_path = format!("/api/charts/{chart_id}/perio/exams/{exam_id}");
    let exam_detail = pool.get_json(&exam_path).await?;
    exam_detail
        .get("revision")
        .and_then(Value::as_i64)
        .ok_or_else(|| "missing revision on scoped perio reload".to_string())
}

struct SeatContext {
    addr: SocketAddr,
    cookie: String,
    offices: Vec<String>,
    week_dates: Vec<String>,
    summary_charts: Vec<String>,
    stop: Arc<AtomicBool>,
    total_requests: Arc<AtomicU64>,
}

async fn run_day_book_seat(seat_idx: usize, ctx: Arc<SeatContext>) -> Result<SeatStats, String> {
    let pool = Arc::new(ClientPool::new(
        ctx.addr,
        ctx.cookie.clone(),
        6,
        Arc::clone(&ctx.total_requests),
    ));
    let mut stats = SeatStats::new();
    let mut step = seat_idx;
    while !ctx.stop.load(Ordering::Relaxed) {
        let office_id = &ctx.offices[step % ctx.offices.len()];
        match step % 4 {
            0 | 1 => {
                let date = &ctx.week_dates[step % ctx.week_dates.len()];
                let path = format!("/api/day-book?office_id={office_id}&date={date}");
                let t0 = Instant::now();
                let _ = pool.get_json(&path).await?;
                stats.day_book.record(t0.elapsed());
            }
            2 => {
                let paths: Vec<String> = ctx
                    .week_dates
                    .iter()
                    .map(|date| format!("/api/day-book?office_id={office_id}&date={date}"))
                    .collect();
                let t0 = Instant::now();
                let _ = parallel_gets(&pool, paths).await?;
                stats.week_view.record(t0.elapsed());
            }
            _ => {
                let query = SEARCH_QUERIES[step % SEARCH_QUERIES.len()];
                let search_path = format!("/api/people?q={query}");
                let t0 = Instant::now();
                let _ = pool.get_json(&search_path).await?;
                stats.people_search.record(t0.elapsed());

                if !ctx.stop.load(Ordering::Relaxed) {
                    let chart_id = &ctx.summary_charts[step % ctx.summary_charts.len()];
                    let summary_path = format!("/api/charts/{chart_id}/summary");
                    let t1 = Instant::now();
                    let _ = pool.get_json(&summary_path).await?;
                    stats.chart_summary.record(t1.elapsed());
                }
            }
        }
        step += 1;
    }
    Ok(stats)
}

async fn run_harness(cli: CliArgs) -> Result<(), String> {
    let spec = cli.scale.spec();
    let _temp_dir;
    let (db_path, reused) = match cli.db_path {
        Some(path) => {
            let exists = path.exists();
            (path, exists)
        }
        None => {
            let dir = tempfile::Builder::new()
                .prefix("prakari-perf-")
                .tempdir()
                .map_err(|err| format!("create temp dir: {err}"))?;
            let path = dir.path().join("perf.sqlite");
            _temp_dir = Some(dir);
            (path, false)
        }
    };

    let seed_duration = if reused {
        None
    } else {
        Some(seed_database(&db_path, spec)?)
    };

    let db_file_bytes = fs::metadata(&db_path)
        .map_err(|err| format!("stat {}: {err}", db_path.display()))?
        .len();

    let open_start = Instant::now();
    let db = Db::open_prakari(&db_path, Clock::System)
        .map_err(|err| format!("Db::open_prakari failed: {err}"))?;
    let open_duration = open_start.elapsed();

    let counts = read_seed_counts(&db)?;
    let today = local_time::today_in_zone(&db, demo::TIMEZONE)
        .map_err(|err| format!("today_in_zone: {err:?}"))?;
    let today_str = today.format("%Y-%m-%d").to_string();
    let week_dates: Vec<String> = (0..6u64)
        .map(|d| {
            today
                .checked_add_days(Days::new(d))
                .unwrap_or(today)
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect();

    let target_chart_id: String = db
        .conn()
        .query_row(
            "SELECT c.id FROM chart c \
             JOIN patient p ON p.id = c.patient_id \
             JOIN person pe ON pe.id = p.person_id \
             WHERE pe.first_name = 'Marisol' AND pe.last_name = 'Vega' AND c.role = 'office' \
             LIMIT 1",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("find target perio chart: {err}"))?;

    let mut summary_charts = vec![target_chart_id.clone()];
    {
        let mut stmt = db
            .conn()
            .prepare("SELECT id FROM chart WHERE role = 'office' ORDER BY id LIMIT 32")
            .map_err(|err| format!("prep summary charts: {err}"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| format!("query summary charts: {err}"))?;
        for row in rows {
            summary_charts.push(row.map_err(|err| format!("read chart id: {err}"))?);
        }
    }

    let offices = vec![DEMO_OFFICE_ID.to_string(), OFFICE_2_ID.to_string()];

    let store = Store::spawn(db);
    let state = AppState::new(store.clone(), Mode::Database);
    let app = router(state, None);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|err| format!("bind 127.0.0.1:0: {err}"))?;
    let addr = listener
        .local_addr()
        .map_err(|err| format!("local_addr: {err}"))?;

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let mut server_handle = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
        })
        .await;
    });

    let cookie = sign_in(addr).await?;
    let run_nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1);

    let warmup_counter = Arc::new(AtomicU64::new(0));
    let perio_pool = Arc::new(ClientPool::new(
        addr,
        cookie.clone(),
        6,
        Arc::clone(&warmup_counter),
    ));
    let (exam_id, mut current_revision, present_teeth) =
        ensure_open_perio_exam(&perio_pool, &target_chart_id, &today_str, run_nonce).await?;
    drop(perio_pool);

    // Reset metrics and snapshot audit_event count right before timed replay.
    let audit_before: i64 = store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
        })
        .await
        .map_err(|_| "store stopped".to_string())?
        .map_err(|err| format!("count audit_event before: {err}"))?;
    store.reset_metrics();

    let total_requests = Arc::new(AtomicU64::new(0));
    let timed_perio_pool = Arc::new(ClientPool::new(
        addr,
        cookie.clone(),
        6,
        Arc::clone(&total_requests),
    ));
    let stop_seats = Arc::new(AtomicBool::new(false));
    let seat_ctx = Arc::new(SeatContext {
        addr,
        cookie: cookie.clone(),
        offices: offices.clone(),
        week_dates: week_dates.clone(),
        summary_charts: summary_charts.clone(),
        stop: Arc::clone(&stop_seats),
        total_requests: Arc::clone(&total_requests),
    });
    let mut seat_tasks = JoinSet::new();
    for seat_idx in 0..cli.seats {
        seat_tasks.spawn(run_day_book_seat(seat_idx, Arc::clone(&seat_ctx)));
    }

    let replay_start = Instant::now();
    let mut perio_stats = LatencyStats::default();
    let cmd_path = format!("/api/charts/{target_chart_id}/commands");

    for probe_idx in 0..cli.probes {
        let tooth = present_teeth[(probe_idx / PERIO_SITES.len()) % present_teeth.len()];
        let site = PERIO_SITES[probe_idx % PERIO_SITES.len()];
        let depth_mm = 2 + (probe_idx % 5) as u8;
        let bleeding = depth_mm >= 5;
        let payload = json!({
            "idempotency_key": format!("perf-probe-{run_nonce}-{probe_idx}"),
            "commands": [
                {
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": target_chart_id,
                        "exam_on": today_str,
                        "entries": [
                            {
                                "teeth": { "first": tooth, "last": tooth },
                                "sites": [site],
                                "depth_mm": depth_mm,
                                "bleeding": bleeding
                            }
                        ],
                        "expected_revision": current_revision
                    }
                }
            ]
        });

        let cycle_start = Instant::now();
        let _ = timed_perio_pool.post_json(&cmd_path, &payload).await?;
        current_revision = match cli.mode {
            ReplayMode::Baseline => {
                run_baseline_chart_reload(
                    &timed_perio_pool,
                    &target_chart_id,
                    &exam_id,
                    &today_str,
                    &offices,
                )
                .await?
            }
            ReplayMode::Scoped => {
                run_scoped_perio_reload(&timed_perio_pool, &target_chart_id, &exam_id).await?
            }
        };
        perio_stats.record(cycle_start.elapsed());
    }

    drop(timed_perio_pool);
    stop_seats.store(true, Ordering::Relaxed);
    let mut combined_seats = SeatStats::new();
    while let Some(joined) = seat_tasks.join_next().await {
        let seat_result = joined.map_err(|err| format!("seat join error: {err}"))??;
        combined_seats.merge(seat_result);
    }
    let replay_elapsed = replay_start.elapsed();

    let metrics_rows = store.metrics_snapshot();
    let audit_after: i64 = store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
        })
        .await
        .map_err(|_| "store stopped".to_string())?
        .map_err(|err| format!("count audit_event after: {err}"))?;

    let _ = shutdown_tx.send(());
    if tokio::time::timeout(Duration::from_secs(2), &mut server_handle)
        .await
        .is_err()
    {
        server_handle.abort();
    }

    let total_http = total_requests.load(Ordering::Relaxed);
    let audit_delta = audit_after - audit_before;

    println!("=== Prakari Performance Harness Report ===");
    println!(
        "Config: scale={} mode={} probes={} seats={} db={}",
        cli.scale.as_str(),
        cli.mode.as_str(),
        cli.probes,
        cli.seats,
        db_path.display()
    );
    match seed_duration {
        Some(dur) => println!("Seed duration: {:.2}s (fresh)", dur.as_secs_f64()),
        None => println!("Seed duration: reused existing DB"),
    }
    println!(
        "DB size: {:.2} MB | Db::open_prakari startup: {:.1} ms",
        db_file_bytes as f64 / (1024.0 * 1024.0),
        open_duration.as_secs_f64() * 1_000.0
    );
    println!(
        "Row counts: patients={} appointments={} reservations={} journal_entries={} journal_lines={} procedures={} receipts={} claims={} merged_patients={}",
        counts.patients,
        counts.appointments,
        counts.reservations,
        counts.journal_entries,
        counts.journal_lines,
        counts.procedures,
        counts.receipts,
        counts.claims,
        counts.merged_patients
    );
    println!(
        "Replay duration: {:.2}s | Total HTTP requests: {} ({:.1} req/s) | audit_event rows inserted: {}",
        replay_elapsed.as_secs_f64(),
        total_http,
        total_http as f64 / replay_elapsed.as_secs_f64().max(0.001),
        audit_delta
    );
    println!();
    println!("Client HTTP Latency (ms):");
    println!(
        "{:<22} {:>7} {:>9} {:>9} {:>9} {:>9}",
        "Workload", "Count", "p50", "p95", "p99", "max"
    );
    let rows = [
        ("perio_probe_cycle", &perio_stats),
        ("day_book", &combined_seats.day_book),
        ("week_view (6x day)", &combined_seats.week_view),
        ("people_search", &combined_seats.people_search),
        ("chart_summary", &combined_seats.chart_summary),
    ];
    for (label, stats) in rows {
        let (count, p50, p95, p99, max) = stats.summary();
        println!(
            "{:<22} {:>7} {:>9.2} {:>9.2} {:>9.2} {:>9.2}",
            label, count, p50, p95, p99, max
        );
    }
    println!();
    println!("Store Queue-Wait & Run-Time Histograms:");
    println!("{}", metrics::format_table(&metrics_rows));

    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };
    match run_harness(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("perf_harness failed: {err}");
            ExitCode::FAILURE
        }
    }
}
