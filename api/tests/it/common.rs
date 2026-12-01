use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

pub fn send_lab_case_to(
    db: &prakari::db::Db,
    request: &prakari::commands::CommandRequest,
    chart_id: &str,
    plan_item_id: &str,
    appointment_id: Option<&str>,
    lab_name: &str,
    due_on: chrono::NaiveDate,
) -> Result<String, prakari::commands::CommandError> {
    let lab_id: String = db
        .conn()
        .query_row("SELECT id FROM lab WHERE name = ?1", [lab_name], |row| {
            row.get(0)
        })
        .unwrap_or_else(|_| {
            let id = prakari::ids::new_ulid(db).unwrap();
            db.conn()
                .execute(
                    "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
                     SELECT ?1, id, ?2, 10 FROM practice",
                    [id.as_str(), lab_name],
                )
                .unwrap();
            id
        });
    db.conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' \
             WHERE id = (SELECT id FROM provider ORDER BY (provider_role = 'dentist') DESC, id LIMIT 1)",
            [],
        )
        .unwrap();
    let provider_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM provider WHERE provider_role = 'dentist' ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    prakari::lab_cases::send_lab_case(
        db,
        request,
        chart_id,
        &prakari::lab_cases::NewLabCase {
            plan_item_ids: &[plan_item_id.to_string()],
            lab_id: &lab_id,
            provider_id: &provider_id,
            material: "Zirconia",
            shade: None,
            impression_on: chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            impression_method: prakari::lab_cases::ImpressionMethod::Impression,
            due_on,
            appointment_id,
        },
    )
}
