use crate::common::*;
use prakari::commands::{self, CommandError};
use prakari::permissions::{Access, Permission};

fn entry(second_denied: bool, second_refused: bool) {
    let books = books();
    let db = &books.db;
    execute(db, "CREATE TABLE scratch (value TEXT NOT NULL)", []);
    let before = count(db, "SELECT COUNT(*) FROM command");
    let audit_before = count(db, "SELECT COALESCE(MAX(position), 0) FROM audit_event");
    let result = commands::run_entry(
        db,
        &request("entry", "hash"),
        Some(&books.patient_id),
        |db| {
            for (operation, key, permission) in [
                ("first", "entry:0", Permission::ChartRecord),
                (
                    "second",
                    "entry:1",
                    if second_denied {
                        Permission::ChartCorrectAny
                    } else {
                        Permission::ChartRecord
                    },
                ),
            ] {
                commands::run(
                    db,
                    operation,
                    &request(key, "hash"),
                    Access {
                        permission,
                        office_id: None,
                    },
                    |db, _| {
                        db.conn()
                            .execute("INSERT INTO scratch VALUES (?1)", [operation])?;
                        if operation == "second" && second_refused {
                            return Err(rusqlite::Error::InvalidQuery);
                        }
                        Ok(operation.to_string())
                    },
                )
                .map_err(|failure| (operation, failure))?;
            }
            Ok(())
        },
    );
    assert!(db.conn().is_autocommit());
    if second_denied || second_refused {
        if second_denied {
            assert!(matches!(
                result,
                Err(CommandError::Forbidden {
                    permission: Permission::ChartCorrectAny
                })
            ));
        } else {
            assert!(matches!(
                result,
                Err(CommandError::Database(rusqlite::Error::InvalidQuery))
            ));
        }
        assert_eq!(count(db, "SELECT COUNT(*) FROM command"), before);
        assert_eq!(count(db, "SELECT COUNT(*) FROM scratch"), 0);
        let mut statement = db.conn().prepare(
            "SELECT action, outcome, permission, target_table, patient_id, command_id FROM audit_event WHERE position > ?1"
        ).unwrap();
        let rows = statement
            .query_map([audit_before], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![(
                "second".into(),
                if second_denied { "denied" } else { "failed" }.into(),
                second_denied.then(|| Permission::ChartCorrectAny.as_str().to_string()),
                "command".into(),
                Some(books.patient_id.clone()),
                None
            )]
        );
    } else {
        result.unwrap();
        assert_eq!(count(db, "SELECT COUNT(*) FROM command"), before + 2);
        let rows = db
            .conn()
            .prepare("SELECT value FROM scratch ORDER BY value")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows, ["first", "second"]);
    }
}

#[test]
fn successful_entry_commits_both_commands_and_scratch_rows() {
    entry(false, false);
}

#[test]
fn refused_entry_rolls_back_siblings_and_audits_only_the_refusal() {
    entry(false, true);
}

#[test]
fn denied_entry_rolls_back_siblings_and_audits_the_missing_permission() {
    entry(true, false);
}
