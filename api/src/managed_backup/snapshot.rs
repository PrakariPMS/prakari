use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use age::Decryptor;
use age::x25519::{Identity, Recipient};
use chrono::{DateTime, FixedOffset};
use prakari::backup::{self, BackupError};
use prakari::sha256::sha256_hex;

use crate::managed_backup::bucket::{BucketError, OperatorBucket, WriteOnlyBucket};
use crate::managed_backup::keys::{KeyError, ManagedBackupKeys, parse_age_identity};
use crate::managed_backup::{ulid_at, utc_stamp, validate_practice_id};

pub const AGE_HEADER_PREFIX: &[u8] = b"age-encryption.org/v1\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseBackupReceipt {
    pub object_key: String,
    pub plaintext_bytes: u64,
    pub encrypted_bytes: u64,
    pub ciphertext_sha256: String,
    pub key_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseRestoreReceipt {
    pub dest_path: PathBuf,
    pub object_key: String,
    pub replaced_path: Option<PathBuf>,
    pub plaintext_bytes: u64,
}

#[derive(Debug)]
pub enum SnapshotError {
    Key(KeyError),
    Bucket(BucketError),
    Backup(BackupError),
    InvalidPracticeId(String),
    RandomGenerationFailed(String),
    InvalidFormat(String),
    AuthenticationFailed,
    Io(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnapshotError::Key(failure) => write!(formatter, "{failure}"),
            SnapshotError::Bucket(failure) => write!(formatter, "{failure}"),
            SnapshotError::Backup(failure) => write!(formatter, "{failure}"),
            SnapshotError::InvalidPracticeId(detail) => formatter.write_str(detail),
            SnapshotError::RandomGenerationFailed(detail) => {
                write!(formatter, "cannot generate snapshot object id: {detail}")
            }
            SnapshotError::InvalidFormat(detail) => {
                write!(formatter, "invalid age snapshot format: {detail}")
            }
            SnapshotError::AuthenticationFailed => {
                formatter.write_str("age snapshot decryption failed: wrong key or tampered data")
            }
            SnapshotError::Io(detail) => write!(formatter, "snapshot I/O error: {detail}"),
        }
    }
}

pub fn encrypt_snapshot(plaintext: &[u8], recipient: &Recipient) -> Result<Vec<u8>, SnapshotError> {
    age::encrypt(recipient, plaintext)
        .map_err(|failure| SnapshotError::InvalidFormat(failure.to_string()))
}

pub fn decrypt_snapshot(ciphertext: &[u8], identity: &Identity) -> Result<Vec<u8>, SnapshotError> {
    if !ciphertext.starts_with(AGE_HEADER_PREFIX) {
        return Err(SnapshotError::InvalidFormat(
            "missing standard age-encryption.org/v1 header".to_string(),
        ));
    }
    let decryptor = Decryptor::new(ciphertext).map_err(|_| SnapshotError::AuthenticationFailed)?;
    let mut reader = decryptor
        .decrypt(std::iter::once(identity as &dyn age::Identity))
        .map_err(|_| SnapshotError::AuthenticationFailed)?;
    let mut plaintext = Vec::new();
    reader
        .read_to_end(&mut plaintext)
        .map_err(|_| SnapshotError::AuthenticationFailed)?;
    Ok(plaintext)
}

pub fn encrypt_and_upload_checked_snapshot(
    checked_sqlite: &Path,
    bucket: &dyn WriteOnlyBucket,
    keys: &ManagedBackupKeys,
    now: DateTime<FixedOffset>,
) -> Result<DatabaseBackupReceipt, SnapshotError> {
    keys.validate().map_err(SnapshotError::Key)?;
    validate_practice_id(&keys.practice_id).map_err(SnapshotError::InvalidPracticeId)?;
    let recipient = keys.db_age_recipient().map_err(SnapshotError::Key)?;

    let plaintext = if backup::is_zstd_file(checked_sqlite)
        .map_err(|failure| SnapshotError::Io(failure.to_string()))?
    {
        let scratch =
            tempfile::tempdir().map_err(|failure| SnapshotError::Io(failure.to_string()))?;
        let decompressed = scratch.path().join("snapshot.sqlite");
        backup::decompress_to(checked_sqlite, &decompressed)
            .map_err(|failure| SnapshotError::Io(failure.to_string()))?;
        let bytes =
            fs::read(&decompressed).map_err(|failure| SnapshotError::Io(failure.to_string()))?;
        let _ = fs::remove_file(&decompressed);
        bytes
    } else {
        fs::read(checked_sqlite).map_err(|failure| SnapshotError::Io(failure.to_string()))?
    };
    let plaintext_bytes = plaintext.len() as u64;
    let encrypted = encrypt_snapshot(&plaintext, &recipient)?;

    let ulid = ulid_at(now).map_err(SnapshotError::RandomGenerationFailed)?;
    let object_key = format!(
        "practices/{}/db/{}-{ulid}.sqlite.age",
        keys.practice_id,
        utc_stamp(now)
    );
    bucket
        .put_object_once(&object_key, &encrypted)
        .map_err(SnapshotError::Bucket)?;

    Ok(DatabaseBackupReceipt {
        object_key,
        plaintext_bytes,
        encrypted_bytes: encrypted.len() as u64,
        ciphertext_sha256: sha256_hex(&encrypted),
        key_fingerprint: keys.fingerprint.clone(),
    })
}

pub fn backup_database_offsite(
    db_path: &Path,
    bucket: &dyn WriteOnlyBucket,
    keys: &ManagedBackupKeys,
    now: DateTime<FixedOffset>,
) -> Result<DatabaseBackupReceipt, SnapshotError> {
    keys.validate().map_err(SnapshotError::Key)?;
    validate_practice_id(&keys.practice_id).map_err(SnapshotError::InvalidPracticeId)?;

    let scratch = tempfile::tempdir().map_err(|failure| SnapshotError::Io(failure.to_string()))?;
    let staged_sqlite = scratch.path().join("snapshot.sqlite");
    backup::backup(db_path, &staged_sqlite, now).map_err(SnapshotError::Backup)?;
    let receipt = encrypt_and_upload_checked_snapshot(&staged_sqlite, bucket, keys, now);
    let _ = fs::remove_file(&staged_sqlite);
    drop(scratch);
    receipt
}

pub fn restore_database_offsite(
    bucket: &dyn OperatorBucket,
    object_key: &str,
    age_secret_key: &str,
    dest_path: &Path,
    now: DateTime<FixedOffset>,
) -> Result<DatabaseRestoreReceipt, SnapshotError> {
    let identity = parse_age_identity(age_secret_key).map_err(SnapshotError::Key)?;
    let encrypted = bucket
        .get_object(object_key)
        .map_err(SnapshotError::Bucket)?;
    let plaintext = decrypt_snapshot(&encrypted, &identity)?;
    let plaintext_bytes = plaintext.len() as u64;

    let scratch = tempfile::tempdir().map_err(|failure| SnapshotError::Io(failure.to_string()))?;
    let decrypted_sqlite = scratch.path().join("restored.sqlite");
    fs::write(&decrypted_sqlite, &plaintext)
        .map_err(|failure| SnapshotError::Io(failure.to_string()))?;

    let replaced_path =
        backup::restore(dest_path, &decrypted_sqlite, now).map_err(SnapshotError::Backup)?;
    let _ = fs::remove_file(&decrypted_sqlite);

    Ok(DatabaseRestoreReceipt {
        dest_path: dest_path.to_path_buf(),
        object_key: object_key.to_string(),
        replaced_path,
        plaintext_bytes,
    })
}
