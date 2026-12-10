#![allow(dead_code)]

pub mod samples;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db, IdSource};
use prakari::ids::new_ulid;
use prakari::imports::{self, ExternalChart};
use prakari::lab_cases::{self, ImpressionMethod, NewLabCase};
use prakari::local_time;
use prakari::patients::{self, NewPatient, NewPerson, NewResponsibleParty};
use prakari::permissions::Permission;

pub fn local_evening_of_service_date_when_utc_is_already_the_next_day() -> DateTime<FixedOffset> {
    FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
        .unwrap()
}

pub fn prakari_db() -> Db {
    let clock = Clock::Fixed(local_evening_of_service_date_when_utc_is_already_the_next_day());
    let mut db = Db::create_prakari_in_memory(clock).unwrap();
    db.set_id_source(IdSource::descending());
    db
}

pub const PRAKARI_PRACTICE: &str = "01JA0000000000000000000001";
pub const PRAKARI_BUILDING: &str = "01JA0000000000000000000002";
pub const PRAKARI_OFFICE: &str = "01JA0000000000000000000003";

pub fn prakari_fixture(db: &Db) {
    prakari_fixture_for_practice(db, PRAKARI_PRACTICE);
}

pub fn prakari_fixture_for_practice(db: &Db, practice_id: &str) {
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
            [practice_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
            [PRAKARI_BUILDING],
        )
        .unwrap();
    insert_prakari_office(db, PRAKARI_OFFICE, practice_id, PRAKARI_BUILDING);
}

pub fn insert_prakari_office(db: &Db, id: &str, practice_id: &str, building_id: &str) {
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
            [id, practice_id, building_id],
        )
        .unwrap();
}

pub fn building_today(db: &Db) -> NaiveDate {
    local_time::local_today(db, PRAKARI_OFFICE).unwrap()
}

pub fn practice_today(db: &Db) -> NaiveDate {
    local_time::practice_today(db, PRAKARI_PRACTICE).unwrap()
}

pub const PRAKARI_ACTOR: &str = "01JA0000000000000000000010";
pub const READER: Reader<'static> = Reader {
    user_id: PRAKARI_ACTOR,
};

const PRAKARI_ACTOR_ROLE: &str = "test-role-prakari-actor";
pub const ROLE_EFFECTIVE_FROM: &str = "2020-01-01";

pub const PRAKARI_ACTOR_PERMISSIONS: [Permission; 29] = [
    Permission::PatientView,
    Permission::PatientEdit,
    Permission::PatientMerge,
    Permission::ScheduleView,
    Permission::ScheduleBook,
    Permission::ChartView,
    Permission::ChartRecord,
    Permission::ChartComplete,
    Permission::ChartCorrectOwn,
    Permission::PlanWrite,
    Permission::NoteView,
    Permission::NoteWrite,
    Permission::NoteSign,
    Permission::MoneyViewLedger,
    Permission::MoneyCharge,
    Permission::MoneyReceive,
    Permission::MoneyDeposit,
    Permission::MoneyReverseOwn,
    Permission::MoneyClosePeriod,
    Permission::ClaimView,
    Permission::ClaimPrepare,
    Permission::ClaimAdjudicate,
    Permission::ClaimPostPayment,
    Permission::ReportProduction,
    Permission::ReportFinancial,
    Permission::SetupOffice,
    Permission::SetupCatalog,
    Permission::UsersManage,
    Permission::ImportRun,
];

pub fn insert_prakari_actor(db: &Db) {
    insert_user(db, PRAKARI_ACTOR, "Front Desk");
    create_role(
        db,
        PRAKARI_ACTOR_ROLE,
        "Scenario suite actor",
        &PRAKARI_ACTOR_PERMISSIONS,
    );
    assign_role(db, PRAKARI_ACTOR, PRAKARI_ACTOR_ROLE, None);
}

pub const PRAKARI_ANY_CORRECTOR: &str = "01JA0000000000000000000199";
const PRAKARI_ANY_CORRECTOR_ROLE: &str = "test-role-prakari-any-corrector";

pub fn insert_prakari_any_corrector(db: &Db) {
    insert_user(db, PRAKARI_ANY_CORRECTOR, "Any Corrector");
    create_role(
        db,
        PRAKARI_ANY_CORRECTOR_ROLE,
        "Corrects any entry",
        &[Permission::ChartCorrectAny, Permission::MoneyReverseAny],
    );
    assign_role(db, PRAKARI_ANY_CORRECTOR, PRAKARI_ANY_CORRECTOR_ROLE, None);
}

pub fn request_by<'a>(
    user_id: &'a str,
    idempotency_key: &'a str,
    request_hash: &'a str,
) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key,
        request_hash,
    }
}

pub fn insert_user(db: &Db, id: &str, name: &str) {
    db.conn()
        .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", [id, name])
        .unwrap();
}

pub fn create_role(db: &Db, role_id: &str, name: &str, permissions: &[Permission]) {
    execute(
        db,
        "INSERT INTO role (id, name) VALUES (?1, ?2)",
        [role_id, name],
    );
    for permission in permissions {
        execute(
            db,
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            [role_id, permission.as_str()],
        );
    }
}

pub fn assign_role_from(
    db: &Db,
    user_id: &str,
    role_id: &str,
    office_id: Option<&str>,
    effective_from: &str,
) -> String {
    let id = new_ulid(db).unwrap();
    execute(
        db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, user_id, role_id, office_id, effective_from],
    );
    id
}

pub fn assign_role(db: &Db, user_id: &str, role_id: &str, office_id: Option<&str>) -> String {
    assign_role_from(db, user_id, role_id, office_id, ROLE_EFFECTIVE_FROM)
}

pub fn insert_override(
    db: &Db,
    user_id: &str,
    permission: Permission,
    effect: &str,
    reason: &str,
    expires_at: &str,
    granted_by: &str,
) {
    execute(
        db,
        "INSERT INTO user_override \
         (id, position, user_id, permission, effect, reason, expires_at, granted_by) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM user_override), \
                 ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            new_ulid(db).unwrap(),
            user_id,
            permission.as_str(),
            effect,
            reason,
            expires_at,
            granted_by
        ],
    );
}

pub fn template_role(db: &Db, template_key: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM role WHERE template_key = ?1",
            [template_key],
            |row| row.get(0),
        )
        .unwrap()
}

pub fn assign_template(
    db: &Db,
    user_id: &str,
    template_key: &str,
    office_id: Option<&str>,
) -> String {
    let role_id = template_role(db, template_key);
    assign_role(db, user_id, &role_id, office_id)
}

pub fn insert_user_with_template(db: &Db, id: &str, name: &str, template_key: &str) {
    insert_user(db, id, name);
    assign_template(db, id, template_key, None);
}

pub const PRAKARI_CHICAGO_BUILDING: &str = "01JA0000000000000000000020";
pub const PRAKARI_CHICAGO_OFFICE: &str = "01JA0000000000000000000021";
pub const PRAKARI_PROVIDER: &str = "01JA0000000000000000000030";
pub const PRAKARI_OTHER_PROVIDER: &str = "01JA0000000000000000000031";
pub const PRAKARI_OPERATORY: &str = "01JA0000000000000000000040";

pub fn insert_prakari_chicago_office(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '2 Lake Street', 'Chicago', 'IL', '60601', 'America/Chicago')",
            [PRAKARI_CHICAGO_BUILDING],
        )
        .unwrap();
    insert_prakari_office(
        db,
        PRAKARI_CHICAGO_OFFICE,
        PRAKARI_PRACTICE,
        PRAKARI_CHICAGO_BUILDING,
    );
}

pub fn insert_prakari_provider(db: &Db, id: &str) {
    db.conn()
        .execute(
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Dr. Grace')",
            [id, PRAKARI_PRACTICE],
        )
        .unwrap();
}

pub fn insert_prakari_operatory(db: &Db, id: &str, office_id: &str) {
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Op 1')",
            [id, office_id],
        )
        .unwrap();
}

pub fn insert_prakari_provider_office(
    db: &Db,
    provider_id: &str,
    office_id: &str,
    effective_from: &str,
    effective_to: Option<&str>,
) {
    db.conn()
        .execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from, effective_to) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![provider_id, office_id, effective_from, effective_to],
        )
        .unwrap();
}

pub struct WeeklyRule<'a> {
    pub office_id: &'a str,
    pub provider_id: Option<&'a str>,
    pub operatory_id: Option<&'a str>,
    pub weekday: i64,
    pub start_time: &'a str,
    pub end_time: &'a str,
    pub effective_from: &'a str,
    pub effective_to: Option<&'a str>,
}

pub fn insert_prakari_availability_rule(db: &Db, rule: &WeeklyRule) {
    db.conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, provider_id, operatory_id, weekday, start_time, end_time, effective_from, effective_to) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                rule.office_id,
                rule.provider_id,
                rule.operatory_id,
                rule.weekday,
                rule.start_time,
                rule.end_time,
                rule.effective_from,
                rule.effective_to,
            ],
        )
        .unwrap();
}

pub const RECEIVABLE: &str = "01JA0000000000000000000111";
pub const PRODUCTION: &str = "01JA0000000000000000000112";
pub const SALES_TAX_PAYABLE: &str = "01JA0000000000000000000113";
pub const DISCOUNT: &str = "01JA0000000000000000000114";
pub const WRITE_OFF: &str = "01JA0000000000000000000115";
pub const PRACTICE_SCHEDULE: &str = "01JA0000000000000000000150";
pub const PROVIDER_SCHEDULE: &str = "01JA0000000000000000000151";
pub const OVERRIDE_SCHEDULE: &str = "01JA0000000000000000000152";
pub const PLAN_SCHEDULE: &str = "01JA0000000000000000000153";
pub const CODE: &str = "01JA0000000000000000000170";
pub const UNDEPOSITED_FUNDS: &str = "01JA0000000000000000000116";
pub const PATIENT_CREDIT: &str = "01JA0000000000000000000117";
pub const OPENING_BALANCE_EQUITY: &str = "01JA0000000000000000000118";
pub const FEE_INCOME: &str = "01JA0000000000000000000129";
pub const FIXTURE_COMMAND: &str = "01JA0000000000000000000180";
pub const PRACTICE_FEE: i64 = 10_000;

pub struct Books {
    pub db: Db,
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
}

impl Drop for Books {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(unbalanced_entries(&self.db), 0);
        }
    }
}

pub fn request<'a>(idempotency_key: &'a str, request_hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key,
        request_hash,
    }
}

pub fn service_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()
}

pub fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

pub fn execute(db: &Db, sql: &str, params: impl rusqlite::Params) {
    db.conn().execute(sql, params).unwrap();
}

pub fn file_billing_identifiers(db: &Db) {
    execute(db, "UPDATE provider SET npi = '1234567890'", []);
    execute(
        db,
        "UPDATE practice SET billing_npi = '0987654321', tax_id = '84-1234567'",
        [],
    );
    execute(db, "UPDATE coverage SET member_id = 'MEMBER-1'", []);
}

pub fn books() -> Books {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    for (id, role) in [
        (RECEIVABLE, "accounts_receivable"),
        (PRODUCTION, "production"),
        (FEE_INCOME, "fee_income"),
        (SALES_TAX_PAYABLE, "sales_tax_payable"),
        (DISCOUNT, "discount"),
        (WRITE_OFF, "contractual_write_off"),
        (UNDEPOSITED_FUNDS, "undeposited_funds"),
        (PATIENT_CREDIT, "patient_credit"),
        (OPENING_BALANCE_EQUITY, "opening_balance_equity"),
    ] {
        execute(
            &db,
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, PRAKARI_PRACTICE, role],
        );
    }
    for (id, name) in [
        (PRACTICE_SCHEDULE, "Standard"),
        (PROVIDER_SCHEDULE, "Dr. Grace"),
        (OVERRIDE_SCHEDULE, "Courtesy"),
        (PLAN_SCHEDULE, "Plan prices"),
    ] {
        execute(
            &db,
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    execute(
        &db,
        "UPDATE practice SET default_fee_schedule_id = ?1 WHERE id = ?2",
        [PRACTICE_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_code(&db, CODE, "T0002");
    insert_fee(&db, PRACTICE_SCHEDULE, CODE, Some(PRACTICE_FEE));
    let (patient_id, person_id) = new_patient(&db, "ada", "Ada", "Lovelace");
    let chart_id = office_chart(&db, &patient_id);
    Books {
        db,
        patient_id,
        person_id,
        chart_id,
    }
}

pub fn new_patient(db: &Db, key: &str, first_name: &str, last_name: &str) -> (String, String) {
    let person_id = patients::create_person(
        db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name,
            last_name,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &request(&format!("{key}-patient"), "hash"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    set_responsible(
        db,
        &format!("{key}-responsible"),
        &patient_id,
        &person_id,
        "2020-01-01",
    );
    (patient_id, person_id)
}

pub fn set_responsible(db: &Db, key: &str, patient_id: &str, person_id: &str, from: &str) {
    patients::set_responsible_party(
        db,
        &request(key, "hash"),
        &NewResponsibleParty {
            patient_id,
            person_id,
            effective_from: date(from),
        },
    )
    .unwrap();
}

pub fn new_person(db: &Db, key: &str, first_name: &str) -> String {
    patients::create_person(
        db,
        &request(key, "hash"),
        &NewPerson {
            first_name,
            last_name: "Hopper",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap()
}

pub fn office_chart(db: &Db, patient_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

pub fn insert_code(db: &Db, id: &str, code: &str) {
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, code],
    );
    insert_code_editions(db, id, code);
}

pub fn insert_code_editions(db: &Db, procedure_code_id: &str, description: &str) {
    for edition in [2025_i64, 2026] {
        let effective_from = format!("{edition}-01-01");
        execute(
            db,
            "INSERT OR IGNORE INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![procedure_code_id, edition, effective_from, description],
        );
    }
}

pub fn insert_fee(db: &Db, schedule: &str, code: &str, amount_cents: Option<i64>) {
    insert_scoped_fee(db, schedule, code, None, amount_cents);
}

pub fn insert_scoped_fee(
    db: &Db,
    schedule: &str,
    code: &str,
    provider_id: Option<&str>,
    amount_cents: Option<i64>,
) {
    execute(
        db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, '2020-01-01', ?4)",
        rusqlite::params![schedule, code, provider_id, amount_cents],
    );
}

pub fn tax_code(db: &Db, code: &str) {
    execute(
        db,
        "UPDATE procedurecode SET is_taxed = 1 WHERE id = ?1",
        [code],
    );
}

pub fn set_office_rate(db: &Db, basis_points: i64) {
    execute(
        db,
        "UPDATE office SET sales_tax_bp = ?1 WHERE id = ?2",
        rusqlite::params![basis_points, PRAKARI_OFFICE],
    );
}

pub fn set_practice_fee(db: &Db, cents: i64) {
    execute(
        db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2 AND procedure_code_id = ?3",
        rusqlite::params![cents, PRACTICE_SCHEDULE, CODE],
    );
}

pub fn whole_mouth() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: None,
        tooth: None,
        surfaces: None,
        region_kind: Some("whole_mouth"),
        region: None,
    }
}

pub fn complete_on(db: &Db, key: &str, chart_id: &str, code: &str, on: NaiveDate) -> String {
    clinical::complete_procedure(
        db,
        &request(key, "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code,
            service_date: on,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

pub fn count(db: &Db, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

pub fn table_rows(db: &Db, table: &str) -> Vec<Vec<(String, String)>> {
    let mut statement = db
        .conn()
        .prepare(&format!("SELECT * FROM \"{table}\""))
        .unwrap();
    let names: Vec<String> = statement.column_names().map(String::from).collect();
    let mut rows: Vec<Vec<(String, String)>> = statement
        .query_map([], |row| {
            names
                .iter()
                .enumerate()
                .map(|(index, name)| Ok((name.clone(), format!("{:?}", row.get_ref(index)?))))
                .collect()
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows.sort();
    rows
}

pub fn unbalanced_entries(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM unbalanced_entries")
}

static TEMP_DIR_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub struct TempDir {
    path: PathBuf,
}

#[must_use]
pub struct TempPath {
    _dir: TempDir,
    path: PathBuf,
}

impl TempDir {
    pub fn file(self, name: &str) -> TempPath {
        let path = self.join(name);
        TempPath { _dir: self, path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TempPath {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl std::ops::Deref for TempPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

pub fn unique_temp_dir(name: &str) -> TempDir {
    let pid = std::process::id();
    let id = TEMP_DIR_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{pid}-{id}-{name}"));
    std::fs::create_dir(&path).unwrap();
    TempDir { path }
}

pub fn imported_chart(books: &Books) -> String {
    imports::import_external_chart(
        &books.db,
        &request("import-chart", "import-chart"),
        &ExternalChart {
            patient_id: &books.patient_id,
            source: "fixture",
            external_id: "other-practice",
            name: "Other practice",
            facts: &[],
        },
    )
    .unwrap()
}

pub const LAB_MATERIAL: &str = "Zirconia";

pub fn lab_named(db: &Db, name: &str) -> String {
    let found: Option<String> = db
        .conn()
        .query_row("SELECT id FROM lab WHERE name = ?1", [name], |row| {
            row.get(0)
        })
        .ok();
    found.unwrap_or_else(|| {
        let id = new_ulid(db).unwrap();
        execute(
            db,
            "INSERT INTO lab (id, practice_id, name, turnaround_business_days) VALUES (?1, ?2, ?3, 10)",
            [id.as_str(), PRAKARI_PRACTICE, name],
        );
        id
    })
}

pub fn make_dentist(db: &Db, provider_id: &str) {
    execute(
        db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [provider_id],
    );
}

pub fn send_lab_case_to(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    plan_item_id: &str,
    appointment_id: Option<&str>,
    lab_name: &str,
    due_on: NaiveDate,
) -> Result<String, CommandError> {
    make_dentist(db, PRAKARI_PROVIDER);
    let lab_id = lab_named(db, lab_name);
    lab_cases::send_lab_case(
        db,
        request,
        chart_id,
        &NewLabCase {
            plan_item_ids: &[plan_item_id.to_string()],
            lab_id: &lab_id,
            provider_id: PRAKARI_PROVIDER,
            material: LAB_MATERIAL,
            shade: None,
            impression_on: date("2020-01-01"),
            impression_method: ImpressionMethod::Impression,
            due_on,
            appointment_id,
        },
    )
}

pub fn an_office_day_before_the_fixture_day() -> DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 10, 30, 12, 0, 0)
        .unwrap()
}
