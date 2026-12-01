use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
use age::x25519::{Identity, Recipient};
use chrono::{DateTime, FixedOffset};
use prakari::ids::fill_random_bytes;
use prakari::sha256::sha256_hex;
use serde::{Deserialize, Serialize};

use crate::managed_backup::recovery_pdf::{RecoverySheetInfo, render_recovery_sheet_pdf};
use crate::managed_backup::{hex_encode, iso_utc, validate_practice_id};

pub const KEYS_FILE_NAME: &str = "keys.json";
pub const RECOVERY_PDF_FILE_NAME: &str = "recovery-sheet.pdf";
pub const RUSTIC_META_DIR_NAME: &str = "rustic-meta";

const MANAGED_BACKUP_DIR_SUFFIX: &str = ".managed-backup";
const STAGED_SUFFIX: &str = ".new";
const FINGERPRINT_DOMAIN: &str = "prakari-managed-backup-keys-v2";
const FINGERPRINT_PREFIX: &str = "sha256:";
const PASSWORD_BYTES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedBackupKeys {
    pub practice_id: String,
    pub practice_name: String,
    pub created_at: String,
    pub db_snapshot_key: String,
    pub db_snapshot_recipient: String,
    pub image_repo_password: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitKeysOutcome {
    pub keys: ManagedBackupKeys,
    pub keys_path: PathBuf,
    pub pdf_path: PathBuf,
    pub rotated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    InvalidPracticeId(String),
    EmptyPracticeName,
    RandomGenerationFailed(String),
    InvalidKeyFormat(String),
    FingerprintMismatch { expected: String, actual: String },
    AlreadyExists(PathBuf),
    Io { path: PathBuf, detail: String },
    Serialization(String),
    Pdf(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::InvalidPracticeId(detail) => formatter.write_str(detail),
            KeyError::EmptyPracticeName => formatter.write_str("practice name cannot be empty"),
            KeyError::RandomGenerationFailed(detail) => {
                write!(formatter, "cannot generate random backup keys: {detail}")
            }
            KeyError::InvalidKeyFormat(detail) => write!(formatter, "invalid backup key: {detail}"),
            KeyError::FingerprintMismatch { expected, actual } => write!(
                formatter,
                "backup key fingerprint mismatch: expected {expected}, found {actual}"
            ),
            KeyError::AlreadyExists(path) => {
                write!(
                    formatter,
                    "{} already exists; pass --rotate to replace keys",
                    path.display()
                )
            }
            KeyError::Io { path, detail } => write!(formatter, "{}: {detail}", path.display()),
            KeyError::Serialization(detail) => {
                write!(formatter, "cannot encode/decode keys: {detail}")
            }
            KeyError::Pdf(detail) => write!(formatter, "cannot render recovery PDF: {detail}"),
        }
    }
}

pub fn default_managed_backup_dir(database: &Path) -> PathBuf {
    let mut name = OsString::from(database.as_os_str());
    name.push(MANAGED_BACKUP_DIR_SUFFIX);
    PathBuf::from(name)
}

pub fn default_rustic_meta_dir(keys_file: &Path) -> PathBuf {
    keys_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(RUSTIC_META_DIR_NAME)
}

pub fn compute_key_fingerprint(db_snapshot_key: &str, image_repo_password: &str) -> String {
    let material = format!("{FINGERPRINT_DOMAIN}\n{db_snapshot_key}\n{image_repo_password}");
    format!("{FINGERPRINT_PREFIX}{}", sha256_hex(material.as_bytes()))
}

pub fn parse_age_identity(secret_key: &str) -> Result<Identity, KeyError> {
    secret_key
        .trim()
        .parse::<Identity>()
        .map_err(|detail| KeyError::InvalidKeyFormat(format!("invalid age identity: {detail}")))
}

pub fn parse_age_recipient(recipient: &str) -> Result<Recipient, KeyError> {
    recipient
        .trim()
        .parse::<Recipient>()
        .map_err(|detail| KeyError::InvalidKeyFormat(format!("invalid age recipient: {detail}")))
}

impl ManagedBackupKeys {
    pub fn generate(
        practice_id: &str,
        practice_name: &str,
        now: DateTime<FixedOffset>,
    ) -> Result<Self, KeyError> {
        validate_practice_id(practice_id).map_err(KeyError::InvalidPracticeId)?;
        let trimmed_name = practice_name.trim();
        if trimmed_name.is_empty() {
            return Err(KeyError::EmptyPracticeName);
        }
        let identity = Identity::generate();
        let db_snapshot_recipient = identity.to_public().to_string();
        let db_snapshot_key = identity.to_string().expose_secret().to_string();
        let mut image_raw = [0u8; PASSWORD_BYTES];
        fill_random_bytes(&mut image_raw)
            .map_err(|failure| KeyError::RandomGenerationFailed(failure.to_string()))?;
        let image_repo_password = hex_encode(&image_raw);
        let fingerprint = compute_key_fingerprint(&db_snapshot_key, &image_repo_password);
        Ok(ManagedBackupKeys {
            practice_id: practice_id.to_string(),
            practice_name: trimmed_name.to_string(),
            created_at: iso_utc(now),
            db_snapshot_key,
            db_snapshot_recipient,
            image_repo_password,
            fingerprint,
        })
    }

    pub fn rotate(&self, now: DateTime<FixedOffset>) -> Result<Self, KeyError> {
        Self::generate(&self.practice_id, &self.practice_name, now)
    }

    pub fn db_age_identity(&self) -> Result<Identity, KeyError> {
        parse_age_identity(&self.db_snapshot_key)
    }

    pub fn db_age_recipient(&self) -> Result<Recipient, KeyError> {
        parse_age_recipient(&self.db_snapshot_recipient)
    }

    pub fn recovery_sheet_info(&self) -> RecoverySheetInfo {
        RecoverySheetInfo {
            practice_id: self.practice_id.clone(),
            practice_name: self.practice_name.clone(),
            created_at: self.created_at.clone(),
            fingerprint: self.fingerprint.clone(),
            db_snapshot_key: self.db_snapshot_key.clone(),
            db_snapshot_recipient: self.db_snapshot_recipient.clone(),
            image_repo_password: self.image_repo_password.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), KeyError> {
        validate_practice_id(&self.practice_id).map_err(KeyError::InvalidPracticeId)?;
        if self.practice_name.trim().is_empty() {
            return Err(KeyError::EmptyPracticeName);
        }
        let identity = self.db_age_identity()?;
        let derived_recipient = identity.to_public().to_string();
        if self.db_snapshot_recipient != derived_recipient {
            return Err(KeyError::InvalidKeyFormat(format!(
                "age recipient {} does not match identity public key {derived_recipient}",
                self.db_snapshot_recipient
            )));
        }
        if self.image_repo_password.trim().is_empty() {
            return Err(KeyError::InvalidKeyFormat(
                "image_repo_password cannot be empty".to_string(),
            ));
        }
        let expected = compute_key_fingerprint(&self.db_snapshot_key, &self.image_repo_password);
        if self.fingerprint != expected {
            return Err(KeyError::FingerprintMismatch {
                expected,
                actual: self.fingerprint.clone(),
            });
        }
        Ok(())
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), KeyError> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|failure| KeyError::Serialization(failure.to_string()))?;
        write_private_file(path, &bytes, true)
    }

    pub fn save_new_to_file(&self, path: &Path) -> Result<(), KeyError> {
        if path.exists() {
            return Err(KeyError::AlreadyExists(path.to_path_buf()));
        }
        self.save_to_file(path)
    }

    pub fn load_from_file(path: &Path) -> Result<Self, KeyError> {
        let text = fs::read_to_string(path).map_err(|failure| KeyError::Io {
            path: path.to_path_buf(),
            detail: failure.to_string(),
        })?;
        let keys: ManagedBackupKeys = serde_json::from_str(&text)
            .map_err(|failure| KeyError::Serialization(failure.to_string()))?;
        keys.validate()?;
        Ok(keys)
    }
}

pub fn init_or_rotate_keys_and_pdf(
    keys_dir: &Path,
    pdf_path: Option<&Path>,
    practice_id: &str,
    practice_name: &str,
    rotate: bool,
    now: DateTime<FixedOffset>,
) -> Result<InitKeysOutcome, KeyError> {
    let keys_path = keys_dir.join(KEYS_FILE_NAME);
    let target_pdf = pdf_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| keys_dir.join(RECOVERY_PDF_FILE_NAME));
    let existed = keys_path.exists();
    if existed && !rotate {
        return Err(KeyError::AlreadyExists(keys_path));
    }
    let keys = if existed {
        let existing = ManagedBackupKeys::load_from_file(&keys_path)?;
        if existing.practice_id != practice_id {
            return Err(KeyError::InvalidPracticeId(format!(
                "existing keys belong to practice {}, not {practice_id}",
                existing.practice_id
            )));
        }
        ManagedBackupKeys::generate(practice_id, practice_name, now)?
    } else {
        ManagedBackupKeys::generate(practice_id, practice_name, now)?
    };
    let pdf_bytes = render_recovery_sheet_pdf(&keys.recovery_sheet_info())
        .map_err(|failure| KeyError::Pdf(failure.to_string()))?;
    let tighten_pdf_parent = pdf_path.is_none();
    write_private_file(&target_pdf, &pdf_bytes, tighten_pdf_parent)?;
    if let Err(failure) = keys.save_to_file(&keys_path) {
        if !existed {
            let _ = fs::remove_file(&target_pdf);
        }
        return Err(failure);
    }
    Ok(InitKeysOutcome {
        keys,
        keys_path,
        pdf_path: target_pdf,
        rotated: existed,
    })
}

fn write_private_file(
    path: &Path,
    bytes: &[u8],
    tighten_existing_parent: bool,
) -> Result<(), KeyError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        if !parent.exists() {
            create_private_dir(parent)?;
        } else if tighten_existing_parent {
            enforce_private_dir_mode(parent)?;
        }
    }
    let mut staged_name = path.as_os_str().to_os_string();
    staged_name.push(STAGED_SUFFIX);
    let staged = PathBuf::from(staged_name);
    let _ = fs::remove_file(&staged);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    restrict_file_to_owner(&mut options);
    let failed = |failure: std::io::Error| KeyError::Io {
        path: path.to_path_buf(),
        detail: failure.to_string(),
    };
    let mut file = options.open(&staged).map_err(failed)?;
    if let Err(failure) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&staged);
        return Err(failed(failure));
    }
    drop(file);
    if let Err(failure) = fs::rename(&staged, path) {
        let _ = fs::remove_file(&staged);
        return Err(failed(failure));
    }
    Ok(())
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> Result<(), KeyError> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(path).map_err(|failure| KeyError::Io {
        path: path.to_path_buf(),
        detail: failure.to_string(),
    })
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> Result<(), KeyError> {
    fs::create_dir_all(path).map_err(|failure| KeyError::Io {
        path: path.to_path_buf(),
        detail: failure.to_string(),
    })
}

#[cfg(unix)]
fn enforce_private_dir_mode(path: &Path) -> Result<(), KeyError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|failure| KeyError::Io {
        path: path.to_path_buf(),
        detail: failure.to_string(),
    })
}

#[cfg(not(unix))]
fn enforce_private_dir_mode(_path: &Path) -> Result<(), KeyError> {
    Ok(())
}

#[cfg(unix)]
fn restrict_file_to_owner(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn restrict_file_to_owner(_options: &mut OpenOptions) {}
