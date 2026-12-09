use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyper::body::Bytes;
use prakari::sha256::sha256_hex;
use rustic_core::{
    BackupOptions, BytesList, ConfigOptions, Credentials, ErrorKind, FileType, Id, KeyOptions,
    LocalDestination, LsOptions, ParentOptions, PathList, ReadBackend, Repository,
    RepositoryBackends, RepositoryOptions, RestoreOptions, RusticError, RusticResult,
    SnapshotOptions, WriteBackend,
};

use crate::managed_backup::bucket::{BucketError, OperatorBucket, WriteOnlyBucket};
use crate::managed_backup::keys::ManagedBackupKeys;
use crate::managed_backup::validate_practice_id;

pub const IMAGE_REPO_SUBPATH: &str = "images";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBackupReceipt {
    pub repo_prefix: String,
    pub snapshot_id: String,
    pub snapshot_key: String,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_unmodified: u64,
    pub data_added: u64,
    pub key_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRestoreReceipt {
    pub repo_prefix: String,
    pub snapshot_id: String,
    pub files_restored: u64,
    pub bytes_restored: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageBackupError {
    InvalidPracticeId(String),
    EmptyPassword,
    MissingShareDir(PathBuf),
    DestinationNotEmpty(PathBuf),
    SymlinkEscape { path: PathBuf },
    SymlinkCycle { path: PathBuf },
    AuthenticationFailed(String),
    Bucket(BucketError),
    Rustic(String),
    Io(String),
}

impl fmt::Display for ImageBackupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageBackupError::InvalidPracticeId(detail) => formatter.write_str(detail),
            ImageBackupError::EmptyPassword => {
                formatter.write_str("image repository password cannot be empty")
            }
            ImageBackupError::MissingShareDir(path) => {
                write!(
                    formatter,
                    "image share directory does not exist: {}",
                    path.display()
                )
            }
            ImageBackupError::DestinationNotEmpty(path) => {
                write!(
                    formatter,
                    "restore destination is not empty: {}",
                    path.display()
                )
            }
            ImageBackupError::SymlinkEscape { path } => {
                write!(
                    formatter,
                    "refusing symlink escaping image share root: {}",
                    path.display()
                )
            }
            ImageBackupError::SymlinkCycle { path } => {
                write!(
                    formatter,
                    "refusing symlink directory cycle inside image share: {}",
                    path.display()
                )
            }
            ImageBackupError::AuthenticationFailed(detail) => {
                write!(
                    formatter,
                    "image repository authentication or decryption failed: {detail}"
                )
            }
            ImageBackupError::Bucket(failure) => write!(formatter, "{failure}"),
            ImageBackupError::Rustic(detail) => {
                write!(formatter, "rustic image backup error: {detail}")
            }
            ImageBackupError::Io(detail) => write!(formatter, "image backup I/O error: {detail}"),
        }
    }
}

pub fn image_repo_prefix(practice_id: &str) -> String {
    format!("practices/{practice_id}/{IMAGE_REPO_SUBPATH}")
}

fn restic_relative_path(tpe: FileType, id: &Id) -> String {
    let hex = id.to_hex();
    let hex_str = hex.as_str();
    match tpe {
        FileType::Config => "config".to_string(),
        FileType::Pack => format!("data/{}/{hex_str}", &hex_str[..2]),
        FileType::Key => format!("keys/{hex_str}"),
        FileType::Index => format!("index/{hex_str}"),
        FileType::Snapshot => format!("snapshots/{hex_str}"),
    }
}

fn restic_object_key(repo_prefix: &str, tpe: FileType, id: &Id) -> String {
    format!("{repo_prefix}/{}", restic_relative_path(tpe, id))
}

fn collect_bytes_list(content: BytesList) -> RusticResult<Vec<u8>> {
    let mut bytes = Vec::with_capacity(content.size());
    let mut reader = content.reader();
    reader.read_to_end(&mut bytes).map_err(|failure| {
        RusticError::with_source(
            ErrorKind::InputOutput,
            "Failed to read bytes list for repository write",
            failure,
        )
    })?;
    Ok(bytes)
}

fn slice_partial(full: &[u8], offset: u32, length: u32) -> RusticResult<Bytes> {
    let start = usize::try_from(offset)
        .map_err(|_| RusticError::new(ErrorKind::InvalidInput, "Partial read offset overflow"))?;
    let len = usize::try_from(length)
        .map_err(|_| RusticError::new(ErrorKind::InvalidInput, "Partial read length overflow"))?;
    let end = start
        .checked_add(len)
        .ok_or_else(|| RusticError::new(ErrorKind::InvalidInput, "Partial read range overflow"))?;
    if end > full.len() {
        return Err(RusticError::new(
            ErrorKind::InputOutput,
            format!(
                "Partial read range {start}..{end} exceeds object size {}",
                full.len()
            ),
        ));
    }
    Ok(Bytes::copy_from_slice(&full[start..end]))
}

pub struct RusticWriteOnlyBackend {
    bucket: Arc<dyn WriteOnlyBucket>,
    repo_prefix: String,
    meta_dir: PathBuf,
}

impl RusticWriteOnlyBackend {
    pub fn new(bucket: Arc<dyn WriteOnlyBucket>, repo_prefix: String, meta_dir: PathBuf) -> Self {
        RusticWriteOnlyBackend {
            bucket,
            repo_prefix,
            meta_dir,
        }
    }

    fn meta_path(&self, tpe: FileType, id: &Id) -> PathBuf {
        self.meta_dir.join(restic_relative_path(tpe, id))
    }

    fn has_local_config(&self) -> bool {
        self.meta_dir.join("config").is_file()
    }
}

impl ReadBackend for RusticWriteOnlyBackend {
    fn location(&self) -> String {
        format!("write-only:{}", self.repo_prefix)
    }

    fn list_with_size(&self, tpe: FileType) -> RusticResult<Vec<(Id, u32)>> {
        if tpe == FileType::Config {
            let config_path = self.meta_dir.join("config");
            return match fs::metadata(&config_path) {
                Ok(meta) => {
                    let size = u32::try_from(meta.len()).unwrap_or(u32::MAX);
                    Ok(vec![(Id::default(), size)])
                }
                Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(failure) => Err(RusticError::with_source(
                    ErrorKind::Backend,
                    "Failed to stat local repository config mirror",
                    failure,
                )),
            };
        }
        let subdir = self.meta_dir.join(tpe.dirname());
        if !subdir.is_dir() {
            return Ok(Vec::new());
        }
        let mut results = Vec::new();
        collect_local_meta_ids(&subdir, &mut results)?;
        Ok(results)
    }

    fn read_full(&self, tpe: FileType, id: &Id) -> RusticResult<Bytes> {
        if tpe == FileType::Pack {
            return Err(RusticError::new(
                ErrorKind::AppendOnly,
                "Reading pack data is forbidden on write-only office credentials",
            ));
        }
        let path = self.meta_path(tpe, id);
        let bytes = fs::read(&path).map_err(|failure| {
            RusticError::with_source(
                ErrorKind::Backend,
                format!(
                    "Failed to read local repository metadata {}",
                    path.display()
                ),
                failure,
            )
        })?;
        Ok(Bytes::from(bytes))
    }

    fn read_partial(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        offset: u32,
        length: u32,
    ) -> RusticResult<Bytes> {
        let full = self.read_full(tpe, id)?;
        slice_partial(&full, offset, length)
    }

    fn warmup_path(&self, tpe: FileType, id: &Id) -> String {
        restic_object_key(&self.repo_prefix, tpe, id)
    }
}

impl WriteBackend for RusticWriteOnlyBackend {
    fn create(&self) -> RusticResult<()> {
        fs::create_dir_all(&self.meta_dir).map_err(|failure| {
            RusticError::with_source(
                ErrorKind::Backend,
                "Failed to create local metadata mirror directory",
                failure,
            )
        })
    }

    fn write_bytes(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        content: BytesList,
    ) -> RusticResult<()> {
        let bytes = collect_bytes_list(content)?;
        let key = restic_object_key(&self.repo_prefix, tpe, id);
        self.bucket
            .put_object_once(&key, &bytes)
            .map_err(|failure| {
                let kind = match failure {
                    BucketError::AlreadyExists(_) | BucketError::DeleteForbidden(_) => {
                        ErrorKind::AppendOnly
                    }
                    _ => ErrorKind::Backend,
                };
                RusticError::new(kind, failure.to_string())
            })?;
        if tpe != FileType::Pack {
            let local_path = self.meta_path(tpe, id);
            if let Some(parent) = local_path.parent() {
                fs::create_dir_all(parent).map_err(|failure| {
                    RusticError::with_source(
                        ErrorKind::Backend,
                        "Failed to create metadata mirror subdirectory",
                        failure,
                    )
                })?;
            }
            fs::write(&local_path, &bytes).map_err(|failure| {
                RusticError::with_source(
                    ErrorKind::Backend,
                    "Failed to write local metadata mirror file",
                    failure,
                )
            })?;
        }
        Ok(())
    }

    fn remove(&self, tpe: FileType, id: &Id, _cacheable: bool) -> RusticResult<()> {
        let key = restic_object_key(&self.repo_prefix, tpe, id);
        Err(RusticError::new(
            ErrorKind::AppendOnly,
            format!("delete forbidden on write-only office credentials: {key}"),
        ))
    }
}

pub struct RusticOperatorBackend {
    bucket: Arc<dyn OperatorBucket>,
    repo_prefix: String,
}

impl RusticOperatorBackend {
    pub fn new(bucket: Arc<dyn OperatorBucket>, repo_prefix: String) -> Self {
        RusticOperatorBackend {
            bucket,
            repo_prefix,
        }
    }
}

impl ReadBackend for RusticOperatorBackend {
    fn location(&self) -> String {
        format!("operator:{}", self.repo_prefix)
    }

    fn list_with_size(&self, tpe: FileType) -> RusticResult<Vec<(Id, u32)>> {
        if tpe == FileType::Config {
            let key = format!("{}/config", self.repo_prefix);
            return match self.bucket.get_object(&key) {
                Ok(bytes) => {
                    let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                    Ok(vec![(Id::default(), size)])
                }
                Err(BucketError::NotFound(_)) => Ok(Vec::new()),
                Err(failure) => Err(RusticError::new(ErrorKind::Backend, failure.to_string())),
            };
        }
        let prefix = format!("{}/{}/", self.repo_prefix, tpe.dirname());
        let keys = self
            .bucket
            .list_prefix(&prefix)
            .map_err(|failure| RusticError::new(ErrorKind::Backend, failure.to_string()))?;
        let mut results = Vec::with_capacity(keys.len());
        for key in keys {
            let Some(file_name) = key.rsplit('/').next() else {
                continue;
            };
            let Ok(id) = file_name.parse::<Id>() else {
                continue;
            };
            let bytes = self
                .bucket
                .get_object(&key)
                .map_err(|failure| RusticError::new(ErrorKind::Backend, failure.to_string()))?;
            let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            results.push((id, size));
        }
        Ok(results)
    }

    fn read_full(&self, tpe: FileType, id: &Id) -> RusticResult<Bytes> {
        let key = restic_object_key(&self.repo_prefix, tpe, id);
        let bytes = self
            .bucket
            .get_object(&key)
            .map_err(|failure| RusticError::new(ErrorKind::Backend, failure.to_string()))?;
        Ok(Bytes::from(bytes))
    }

    fn read_partial(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        offset: u32,
        length: u32,
    ) -> RusticResult<Bytes> {
        let full = self.read_full(tpe, id)?;
        slice_partial(&full, offset, length)
    }

    fn warmup_path(&self, tpe: FileType, id: &Id) -> String {
        restic_object_key(&self.repo_prefix, tpe, id)
    }
}

impl WriteBackend for RusticOperatorBackend {
    fn write_bytes(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        content: BytesList,
    ) -> RusticResult<()> {
        let bytes = collect_bytes_list(content)?;
        let key = restic_object_key(&self.repo_prefix, tpe, id);
        self.bucket
            .put_object_once(&key, &bytes)
            .map_err(|failure| RusticError::new(ErrorKind::Backend, failure.to_string()))
    }

    fn remove(&self, tpe: FileType, id: &Id, _cacheable: bool) -> RusticResult<()> {
        let key = restic_object_key(&self.repo_prefix, tpe, id);
        self.bucket
            .delete_object(&key)
            .map_err(|failure| RusticError::new(ErrorKind::Backend, failure.to_string()))
    }
}

fn collect_local_meta_ids(dir: &Path, out: &mut Vec<(Id, u32)>) -> RusticResult<()> {
    let entries = fs::read_dir(dir).map_err(|failure| {
        RusticError::with_source(
            ErrorKind::Backend,
            "Failed to list local repository metadata directory",
            failure,
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|failure| {
            RusticError::with_source(
                ErrorKind::Backend,
                "Failed to read local metadata entry",
                failure,
            )
        })?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|failure| {
            RusticError::with_source(
                ErrorKind::Backend,
                "Failed to inspect local metadata entry",
                failure,
            )
        })?;
        if meta.is_dir() {
            collect_local_meta_ids(&path, out)?;
        } else if meta.is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && let Ok(id) = name.parse::<Id>()
        {
            let size = u32::try_from(meta.len()).unwrap_or(u32::MAX);
            out.push((id, size));
        }
    }
    Ok(())
}

pub fn backup_images_offsite(
    share_dir: &Path,
    bucket: Arc<dyn WriteOnlyBucket>,
    meta_dir: &Path,
    keys: &ManagedBackupKeys,
) -> Result<ImageBackupReceipt, ImageBackupError> {
    validate_practice_id(&keys.practice_id).map_err(ImageBackupError::InvalidPracticeId)?;
    let password = keys.image_repo_password.trim();
    if password.is_empty() {
        return Err(ImageBackupError::EmptyPassword);
    }
    if !share_dir.is_dir() {
        return Err(ImageBackupError::MissingShareDir(share_dir.to_path_buf()));
    }
    let canonical_root =
        fs::canonicalize(share_dir).map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
    let mut visited_dirs = BTreeSet::new();
    visited_dirs.insert(canonical_root.clone());
    validate_share_tree(&canonical_root, &canonical_root, &mut visited_dirs)?;

    let repo_prefix = image_repo_prefix(&keys.practice_id);
    let backend = Arc::new(RusticWriteOnlyBackend::new(
        bucket,
        repo_prefix.clone(),
        meta_dir.to_path_buf(),
    ));
    let initialized = backend.has_local_config();
    let backends = RepositoryBackends::new(backend, None);
    let repo_opts = RepositoryOptions::default().no_cache(true);
    let credentials = Credentials::password(password);

    let open_repo = if initialized {
        Repository::new(&repo_opts, &backends)
            .map_err(map_rustic_error)?
            .open(&credentials)
            .map_err(map_rustic_error)?
    } else {
        let key_opts = KeyOptions::default();
        let config_opts = ConfigOptions::default().set_version(2u32);
        Repository::new(&repo_opts, &backends)
            .map_err(map_rustic_error)?
            .init(&credentials, &key_opts, &config_opts)
            .map_err(map_rustic_error)?
    };

    let indexed_repo = open_repo.to_indexed_ids().map_err(map_rustic_error)?;
    let share_str = canonical_root.to_str().ok_or_else(|| {
        ImageBackupError::Io(format!(
            "share path is not valid UTF-8: {}",
            canonical_root.display()
        ))
    })?;
    let source = PathList::from_string(share_str)
        .map_err(map_rustic_error)?
        .sanitize()
        .map_err(|failure| ImageBackupError::Rustic(failure.to_string()))?;

    let mut backup_opts = BackupOptions::default();
    backup_opts.as_path = Some(PathBuf::from("/"));
    backup_opts.parent_opts = ParentOptions::default().force(true);
    backup_opts.excludes.globs = vec!["!**/.ingest-*.tmp".to_string()];

    let snap_opts = SnapshotOptions::default().host("prakari-office".to_string());
    let snap = snap_opts.to_snapshot().map_err(map_rustic_error)?;
    let finished = indexed_repo
        .backup(&backup_opts, &source, snap)
        .map_err(map_rustic_error)?;

    let snapshot_id = finished.id.to_hex().to_string();
    let summary = finished.summary;
    Ok(ImageBackupReceipt {
        snapshot_key: format!("{repo_prefix}/snapshots/{snapshot_id}"),
        repo_prefix,
        snapshot_id,
        files_new: summary.as_ref().map_or(0, |s| s.files_new),
        files_changed: summary.as_ref().map_or(0, |s| s.files_changed),
        files_unmodified: summary.as_ref().map_or(0, |s| s.files_unmodified),
        data_added: summary.as_ref().map_or(0, |s| s.data_added),
        key_fingerprint: keys.fingerprint.clone(),
    })
}

pub fn restore_images_offsite(
    bucket: Arc<dyn OperatorBucket>,
    practice_id: &str,
    snapshot_selector: &str,
    image_repo_password: &str,
    dest_dir: &Path,
) -> Result<ImageRestoreReceipt, ImageBackupError> {
    validate_practice_id(practice_id).map_err(ImageBackupError::InvalidPracticeId)?;
    let password = image_repo_password.trim();
    if password.is_empty() {
        return Err(ImageBackupError::EmptyPassword);
    }
    if dest_dir.exists() {
        let mut entries =
            fs::read_dir(dest_dir).map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
        if entries.next().is_some() {
            return Err(ImageBackupError::DestinationNotEmpty(
                dest_dir.to_path_buf(),
            ));
        }
    }

    let repo_prefix = image_repo_prefix(practice_id);
    verify_restic_repo_hashes(bucket.as_ref(), &repo_prefix)?;
    let backend = Arc::new(RusticOperatorBackend::new(bucket, repo_prefix.clone()));
    let backends = RepositoryBackends::new(backend, None);
    let repo_opts = RepositoryOptions::default().no_cache(true);
    let credentials = Credentials::password(password);

    let open_repo = Repository::new(&repo_opts, &backends)
        .map_err(map_rustic_error)?
        .open(&credentials)
        .map_err(map_rustic_error)?;
    let indexed_repo = open_repo.to_indexed().map_err(map_rustic_error)?;

    let selector = if snapshot_selector.trim().is_empty() {
        "latest"
    } else {
        snapshot_selector.trim()
    };
    let snap = indexed_repo
        .get_snapshot_from_str(selector, |_| true)
        .map_err(map_rustic_error)?;
    let snapshot_id = snap.id.to_hex().to_string();
    let root_node = indexed_repo
        .node_from_snapshot_and_path(&snap, "")
        .map_err(map_rustic_error)?;

    fs::create_dir_all(dest_dir).map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
    let dest_str = dest_dir.to_str().ok_or_else(|| {
        ImageBackupError::Io(format!(
            "destination path is not valid UTF-8: {}",
            dest_dir.display()
        ))
    })?;
    let dest = LocalDestination::new(dest_str, true, false).map_err(map_rustic_error)?;
    let restore_opts = RestoreOptions::default().no_ownership(true);
    let ls_opts = LsOptions::default();

    let ls_prepare = indexed_repo
        .ls(&root_node, &ls_opts)
        .map_err(map_rustic_error)?;
    let plan = indexed_repo
        .prepare_restore(&restore_opts, ls_prepare, &dest, false)
        .map_err(map_rustic_error)?;
    let files_restored = plan.stats.files.restore;
    let bytes_restored = plan.restore_size;

    let ls_restore = indexed_repo
        .ls(&root_node, &ls_opts)
        .map_err(map_rustic_error)?;
    indexed_repo
        .restore(plan, &restore_opts, ls_restore, &dest)
        .map_err(map_rustic_error)?;

    Ok(ImageRestoreReceipt {
        repo_prefix,
        snapshot_id,
        files_restored,
        bytes_restored,
    })
}

#[allow(clippy::boxed_local)]
fn map_rustic_error(error: Box<RusticError>) -> ImageBackupError {
    let summary = error.display_log();
    if error.is_incorrect_password()
        || summary.contains("related to cryptographic")
        || summary.contains("related to credentials")
        || summary.contains("MAC")
    {
        ImageBackupError::AuthenticationFailed(summary)
    } else {
        ImageBackupError::Rustic(summary)
    }
}

fn verify_restic_repo_hashes(
    bucket: &dyn OperatorBucket,
    repo_prefix: &str,
) -> Result<(), ImageBackupError> {
    for subdir in ["keys", "index", "snapshots", "data"] {
        let prefix = format!("{repo_prefix}/{subdir}/");
        let keys = bucket
            .list_prefix(&prefix)
            .map_err(ImageBackupError::Bucket)?;
        for key in keys {
            let Some(expected_hex) = key.rsplit('/').next() else {
                continue;
            };
            if expected_hex.len() != 64 || !expected_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let bytes = bucket.get_object(&key).map_err(ImageBackupError::Bucket)?;
            let actual_hex = sha256_hex(&bytes);
            if actual_hex != expected_hex {
                return Err(ImageBackupError::AuthenticationFailed(format!(
                    "repository object {key} integrity check failed: expected sha256 {expected_hex}, got {actual_hex}"
                )));
            }
        }
    }
    Ok(())
}

fn validate_share_tree(
    canonical_root: &Path,
    dir: &Path,
    visited_dirs: &mut BTreeSet<PathBuf>,
) -> Result<(), ImageBackupError> {
    let entries = fs::read_dir(dir).map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
        if meta.file_type().is_symlink() {
            let resolved = fs::canonicalize(&path)
                .map_err(|_| ImageBackupError::SymlinkEscape { path: path.clone() })?;
            if !resolved.starts_with(canonical_root) {
                return Err(ImageBackupError::SymlinkEscape { path });
            }
            if resolved.is_dir() {
                if !visited_dirs.insert(resolved.clone()) {
                    return Err(ImageBackupError::SymlinkCycle { path });
                }
                validate_share_tree(canonical_root, &resolved, visited_dirs)?;
            }
        } else if meta.is_dir() {
            let canonical_dir = fs::canonicalize(&path)
                .map_err(|failure| ImageBackupError::Io(failure.to_string()))?;
            if !canonical_dir.starts_with(canonical_root) {
                return Err(ImageBackupError::SymlinkEscape { path });
            }
            if visited_dirs.insert(canonical_dir.clone()) {
                validate_share_tree(canonical_root, &canonical_dir, visited_dirs)?;
            }
        }
    }
    Ok(())
}
