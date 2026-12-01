use std::path::PathBuf;
use std::process::ExitCode;

use prakari::db::{Clock, Db};

const PRACTICE: &str = "01JE0000000000000000000001";
const BUILDING: &str = "01JE0000000000000000000002";
const OFFICE: &str = "01JE0000000000000000000003";
const OWNER: &str = "01JE0000000000000000000010";
const OPERATORIES: [(&str, &str); 2] = [
    ("01JE0000000000000000000021", "Op 1"),
    ("01JE0000000000000000000022", "Op 2"),
];

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: synthetic_office <new prakari file>");
        return ExitCode::from(2);
    };
    match create(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

fn create(path: &PathBuf) -> Result<(), String> {
    let db =
        Db::create_prakari_file(path, Clock::System).map_err(|failure| format!("{failure:?}"))?;
    let conn = db.conn();
    let steps = [
        (
            "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Synthetic Dental', 'America/Denver')",
            PRACTICE,
        ),
        (
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
            BUILDING,
        ),
        (
            "INSERT INTO user (id, name, login) VALUES (?1, 'Owner', 'owner')",
            OWNER,
        ),
        (
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA0000000000000000000901', ?1, id, '2020-01-01' FROM role WHERE template_key = 'own'",
            OWNER,
        ),
    ];
    for (sql, id) in steps {
        conn.execute(sql, [id])
            .map_err(|failure| failure.to_string())?;
    }
    conn.execute(
        "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
        [OFFICE, PRACTICE, BUILDING],
    )
    .map_err(|failure| failure.to_string())?;
    for (id, name) in OPERATORIES {
        conn.execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, ?3)",
            [id, OFFICE, name],
        )
        .map_err(|failure| failure.to_string())?;
    }
    Ok(())
}
