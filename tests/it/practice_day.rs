use crate::common::*;
use chrono::DateTime;
use prakari::access::{self, AccessError, RoleAssignment};
use prakari::access_review::{self, DenialWindow};
use prakari::commands::{CommandError, Reader};
use prakari::dates::instant_text;
use prakari::db::{Clock, Db};
use prakari::journal::{self, JournalError};
use prakari::local_time;
use prakari::permissions::{self, Access, Permission};
use prakari::plans::{self, PlanItemWarning, PlanTarget, PlanVersion, PlanWarning, PlannedItem};
use prakari::procedure_codes::{self, EditionImport, EditionRow};
use prakari::users;

const DEACTIVATOR: &str = "01JA0000000000000000000501";
const TARGET: &str = "01JA0000000000000000000502";
const STARTS_ON_PRACTICE_DAY: &str = "01JA0000000000000000000503";
const STARTS_ON_SERVER_DAY: &str = "01JA0000000000000000000504";
const OWNER: &str = "01JA0000000000000000000505";
const SECOND_OWNER: &str = "01JA0000000000000000000506";
const HYGIENIST: &str = "01JA0000000000000000000507";
const FRONT_DESK: &str = "01JA0000000000000000000508";
const MANAGER: &str = "01JA0000000000000000000509";
const ROLE: &str = "role-starting-soon";
const SERVER_NEW_YEAR_WHILE_DENVER_IS_STILL_OLD_YEAR: &str = "2027-01-01T10:00:00+09:00";
const SERVER_AND_DENVER_BOTH_IN_NEW_YEAR: &str = "2027-01-01T20:00:00+09:00";
const DENIED_AT_DENVER_EVENING_SERVER_NEXT_DAY: &str = "2026-11-05T03:00:00+00:00";
const SERVER_A_DAY_AHEAD_OF_DENVER: &str = "2026-11-05T14:00:00+09:00";
const SERVER_MORNING_OF_DENVER_PREVIOUS_DAY: &str = "2026-11-05T02:00:00+09:00";
const SERVER_EVENING_BEFORE_SERVER_MIDNIGHT: &str = "2026-11-04T22:00:00+09:00";
const SERVER_AFTER_DENVER_MIDNIGHT: &str = "2026-11-05T16:30:00+09:00";
const DENVER_DAY: &str = "2026-11-04";
const SERVER_DAY: &str = "2026-11-05";

fn clock_at(text: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(text).unwrap())
}

fn books_with_server_ahead_of_denver() -> Books {
    let mut books = books();
    books.db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    books
}

fn close_through(books: &Books, through: &str) -> Result<String, CommandError> {
    journal::close_period(
        &books.db,
        &request("close", "hash"),
        PRAKARI_PRACTICE,
        date(through),
    )
}

fn holds_chart_view(db: &Db, user_id: &str) -> bool {
    permissions::permits(
        db,
        user_id,
        &Access {
            permission: Permission::ChartView,
            office_id: None,
        },
    )
    .unwrap()
}

fn user_with_role_starting(db: &Db, user_id: &str, starts_on: &str) {
    insert_user(db, user_id, "Starter");
    assign_role_from(db, user_id, ROLE, None, starts_on);
}

fn deactivation_pair() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, DEACTIVATOR, "Manager", "om");
    insert_user_with_template(&db, TARGET, "Front Desk", "fd");
    db
}

fn deactivate(db: &Db) {
    access::deactivate_user(db, &request_by(DEACTIVATOR, "deactivate", "hash"), TARGET).unwrap();
}

fn undo(db: &Db) -> Result<String, CommandError> {
    access::undo_deactivation(db, &request_by(DEACTIVATOR, "undo", "hash"), TARGET)
}

#[test]
fn closing_through_the_practice_day_succeeds_when_the_server_date_is_a_day_ahead() {
    let books = books_with_server_ahead_of_denver();
    close_through(&books, DENVER_DAY).unwrap();
}

#[test]
fn closing_through_the_servers_later_date_is_refused_as_in_the_future() {
    let books = books_with_server_ahead_of_denver();
    let outcome = close_through(&books, SERVER_DAY);
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(
            JournalError::ClosedThroughInTheFuture
        ))
    ));
}

#[test]
fn a_role_starting_on_the_practice_day_is_held_and_one_starting_on_the_servers_later_date_is_not() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    create_role(&db, ROLE, "Starting soon", &[Permission::ChartView]);
    user_with_role_starting(&db, STARTS_ON_PRACTICE_DAY, DENVER_DAY);
    user_with_role_starting(&db, STARTS_ON_SERVER_DAY, SERVER_DAY);
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    assert!(holds_chart_view(&db, STARTS_ON_PRACTICE_DAY));
    assert!(!holds_chart_view(&db, STARTS_ON_SERVER_DAY));
}

#[test]
fn a_deactivation_can_be_undone_the_same_practice_day_after_the_server_date_changed() {
    let mut db = deactivation_pair();
    db.set_clock(clock_at(SERVER_EVENING_BEFORE_SERVER_MIDNIGHT));
    deactivate(&db);
    db.set_clock(clock_at(SERVER_MORNING_OF_DENVER_PREVIOUS_DAY));
    undo(&db).unwrap();
}

#[test]
fn a_deactivation_cannot_be_undone_once_the_practice_day_changed_though_the_server_date_did_not() {
    let mut db = deactivation_pair();
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    deactivate(&db);
    db.set_clock(clock_at(SERVER_AFTER_DENVER_MIDNIGHT));
    assert!(matches!(
        undo(&db),
        Err(CommandError::Access(AccessError::DeactivationNotToday))
    ));
}

#[test]
fn the_practice_day_is_the_date_in_the_practice_timezone() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    assert_eq!(practice_today(&db), date(DENVER_DAY));
    let instant = date(SERVER_DAY).and_hms_opt(5, 0, 0).unwrap();
    assert_eq!(
        local_time::practice_date_at(&db, PRAKARI_PRACTICE, instant).unwrap(),
        date(DENVER_DAY)
    );
}

fn retiring_editions(books: &Books, retiring_edition: i32) {
    for (edition, is_deleted) in [(2025, false), (retiring_edition, true)] {
        let rows = [EditionRow {
            code: "T1003",
            description: "Gamma",
            is_deleted,
            replacement_codes: &[],
        }];
        let key = format!("edition-{edition}");
        procedure_codes::confirm_edition(
            &books.db,
            &request(&key, &key),
            &EditionImport {
                practice_id: PRAKARI_PRACTICE,
                edition,
                rows: &rows,
            },
        )
        .unwrap();
    }
}

fn gamma_code_id(books: &Books) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM procedurecode WHERE practice_id = ?1 AND code = 'T1003'",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap()
}

fn retirement_label(books: &Books) -> Option<i32> {
    let procedure_id = complete_on(
        &books.db,
        "complete",
        &books.chart_id,
        &gamma_code_id(books),
        date("2025-03-01"),
    );
    procedure_codes::procedure_code_label(&books.db, &procedure_id)
        .unwrap()
        .unwrap()
        .retired_in
}

fn retirement_warnings(books: &Books) -> Vec<PlanItemWarning> {
    plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[PlannedItem {
                procedure_code_id: &gamma_code_id(books),
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .warnings
}

fn retired_in_2027_warning() -> Vec<PlanItemWarning> {
    vec![PlanItemWarning {
        item_index: 0,
        warning: PlanWarning::RetiredCode {
            retired_in: 2027,
            replacement_code_ids: Vec::new(),
        },
    }]
}

fn books_whose_gamma_code_retires_in_2027_with_server_at(server_instant: &str) -> Books {
    let mut books = books();
    retiring_editions(&books, 2027);
    books.db.set_clock(clock_at(server_instant));
    books
}

#[test]
fn a_code_retired_on_the_servers_later_new_year_day_is_not_yet_retired_for_the_practice() {
    let books = books_whose_gamma_code_retires_in_2027_with_server_at(
        SERVER_NEW_YEAR_WHILE_DENVER_IS_STILL_OLD_YEAR,
    );
    assert_eq!(retirement_label(&books), None);
}

#[test]
fn a_code_retired_on_the_practice_day_is_labelled_retired() {
    let books =
        books_whose_gamma_code_retires_in_2027_with_server_at(SERVER_AND_DENVER_BOTH_IN_NEW_YEAR);
    assert_eq!(retirement_label(&books), Some(2027));
}

#[test]
fn planning_a_code_retired_on_the_servers_later_new_year_day_does_not_warn_for_the_practice() {
    let books = books_whose_gamma_code_retires_in_2027_with_server_at(
        SERVER_NEW_YEAR_WHILE_DENVER_IS_STILL_OLD_YEAR,
    );
    assert_eq!(retirement_warnings(&books), []);
}

#[test]
fn planning_a_code_retired_on_the_practice_day_warns() {
    let books =
        books_whose_gamma_code_retires_in_2027_with_server_at(SERVER_AND_DENVER_BOTH_IN_NEW_YEAR);
    assert_eq!(retirement_warnings(&books), retired_in_2027_warning());
}

fn user_with_template_starting(db: &Db, user_id: &str, template_key: &str, starts_on: &str) {
    insert_user(db, user_id, user_id);
    assign_role_from(
        db,
        user_id,
        &template_role(db, template_key),
        None,
        starts_on,
    );
}

fn deny_ten_times(db: &Db, user_id: &str, at: &str) {
    let instant = DateTime::parse_from_rfc3339(at).unwrap().naive_utc();
    for _ in 0..10 {
        execute(
            db,
            "INSERT INTO audit_event \
             (id, position, occurred_at, user_id, action, target_table, target_id, outcome, permission) \
             VALUES (?3, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, 'fixture_read', 'command', 'fixture', 'denied', 'chart.view')",
            [
                instant_text(instant),
                user_id.to_string(),
                prakari::ids::new_ulid(db).unwrap(),
            ],
        );
    }
}

#[test]
fn a_denial_counts_toward_the_role_held_on_the_practice_day_not_one_starting_on_the_servers_date() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, OWNER, "Owner", "own");
    user_with_template_starting(&db, FRONT_DESK, "fd", DENVER_DAY);
    user_with_template_starting(&db, HYGIENIST, "hyg", SERVER_DAY);
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    deny_ten_times(&db, FRONT_DESK, DENIED_AT_DENVER_EVENING_SERVER_NEXT_DAY);
    deny_ten_times(&db, HYGIENIST, DENIED_AT_DENVER_EVENING_SERVER_NEXT_DAY);
    let found =
        access_review::repeated_denials(&db, &Reader { user_id: OWNER }, &DenialWindow::default())
            .unwrap();
    let roles: Vec<&str> = found.iter().map(|found| found.role_name.as_str()).collect();
    assert_eq!(roles, ["Front desk"]);
}

fn manager_with_server_ahead_of_denver() -> Db {
    let mut db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, MANAGER, "Manager", "om");
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    db
}

fn assignment_of(db: &Db, user_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn effective_to(db: &Db, assignment: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT effective_to FROM user_role WHERE id = ?1",
            [assignment],
            |row| row.get(0),
        )
        .unwrap()
}

fn front_desk_role_ending_on(db: &Db, ends_on: &str) -> String {
    insert_user_with_template(db, FRONT_DESK, "Front Desk", "fd");
    let assignment = assignment_of(db, FRONT_DESK);
    execute(
        db,
        "UPDATE user_role SET effective_to = ?1 WHERE id = ?2",
        rusqlite::params![ends_on, assignment],
    );
    assignment
}

#[test]
fn a_role_ending_on_the_servers_later_date_is_not_yet_ended_and_ends_on_the_practice_day() {
    let db = manager_with_server_ahead_of_denver();
    let assignment = front_desk_role_ending_on(&db, SERVER_DAY);
    access::end_role(&db, &request_by(MANAGER, "end", "hash"), &assignment).unwrap();
    assert_eq!(effective_to(&db, &assignment).as_deref(), Some(DENVER_DAY));
}

#[test]
fn a_role_that_ended_on_the_practice_day_cannot_be_ended_again() {
    let db = manager_with_server_ahead_of_denver();
    let assignment = front_desk_role_ending_on(&db, DENVER_DAY);
    assert!(matches!(
        access::end_role(&db, &request_by(MANAGER, "end", "hash"), &assignment),
        Err(CommandError::Access(AccessError::AssignmentAlreadyEnded))
    ));
}

#[test]
fn a_new_role_assignment_starts_on_the_practice_day_not_the_servers_date() {
    let db = manager_with_server_ahead_of_denver();
    insert_user(&db, FRONT_DESK, "Front Desk");
    let role_id = template_role(&db, "fd");
    access::assign_role(
        &db,
        &request_by(MANAGER, "assign", "hash"),
        &RoleAssignment {
            user_id: FRONT_DESK,
            role_id: &role_id,
            office_id: None,
        },
    )
    .unwrap();
    let effective_from: String = db
        .conn()
        .query_row(
            "SELECT effective_from FROM user_role WHERE user_id = ?1",
            [FRONT_DESK],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(effective_from, DENVER_DAY);
}

#[test]
fn an_owner_role_starting_on_the_servers_later_date_is_not_the_owner_yet() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    user_with_template_starting(&db, OWNER, "own", SERVER_DAY);
    user_with_template_starting(&db, SECOND_OWNER, "own", DENVER_DAY);
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    assert_eq!(
        users::owner_user_id(&db).unwrap().as_deref(),
        Some(SECOND_OWNER)
    );
}

#[test]
fn editing_a_role_the_editor_holds_only_from_the_servers_later_date_is_not_a_self_edit() {
    let mut db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, OWNER, "Owner", "own");
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    let front_desk_role = template_role(&db, "fd");
    assign_role_from(&db, OWNER, &front_desk_role, None, SERVER_DAY);
    db.set_clock(clock_at(SERVER_A_DAY_AHEAD_OF_DENVER));
    access::edit_role(
        &db,
        &request_by(OWNER, "edit", "hash"),
        &front_desk_role,
        &[Permission::ChartView],
    )
    .unwrap();
}
