use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::NaiveDateTime;
use prakari::dates::{instant_text, parse_instant};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};

const TLS_DIR_SUFFIX: &str = ".tls";
const STAGED_SUFFIX: &str = ".new";
const ENROLMENT_FILE: &str = "enrolment.json";
const ACCOUNT_KEY_FILE: &str = "account.key";
const CERT_FILE: &str = "cert.pem";
const KEY_FILE: &str = "key.pem";
const META_FILE: &str = "meta.json";
const LABEL_LENGTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalFailureKind {
    ServiceUnreachable,
    DnsNotPropagated,
    RateLimited,
}

impl RenewalFailureKind {
    pub fn reason_text(self) -> &'static str {
        match self {
            RenewalFailureKind::ServiceUnreachable => "service unreachable",
            RenewalFailureKind::DnsNotPropagated => "DNS not propagated",
            RenewalFailureKind::RateLimited => "rate limited",
        }
    }
}

impl fmt::Display for RenewalFailureKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason_text())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewalFailureReason {
    pub kind: RenewalFailureKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrolmentState {
    pub label: String,
    pub domain: String,
    pub hostname: String,
    pub credential_token: String,
    pub last_lan_ip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertMetadata {
    pub issued_at: String,
    pub expires_at: String,
    pub serial: String,
    pub ari_window_start: Option<String>,
    pub last_renewal_error: Option<RenewalFailureReason>,
    pub last_renewal_attempt: Option<String>,
}

impl CertMetadata {
    pub fn issued_at_utc(&self) -> Option<NaiveDateTime> {
        parse_instant(&self.issued_at)
    }

    pub fn expires_at_utc(&self) -> Option<NaiveDateTime> {
        parse_instant(&self.expires_at)
    }

    pub fn ari_window_start_utc(&self) -> Option<NaiveDateTime> {
        self.ari_window_start.as_deref().and_then(parse_instant)
    }

    pub fn last_renewal_attempt_utc(&self) -> Option<NaiveDateTime> {
        self.last_renewal_attempt.as_deref().and_then(parse_instant)
    }

    pub fn from_instants(
        issued_at: NaiveDateTime,
        expires_at: NaiveDateTime,
        serial: String,
        ari_window_start: Option<NaiveDateTime>,
    ) -> Self {
        CertMetadata {
            issued_at: instant_text(issued_at),
            expires_at: instant_text(expires_at),
            serial,
            ari_window_start: ari_window_start.map(instant_text),
            last_renewal_error: None,
            last_renewal_attempt: None,
        }
    }
}

pub fn default_tls_dir(database: &Path) -> PathBuf {
    let mut name = OsString::from(database.as_os_str());
    name.push(TLS_DIR_SUFFIX);
    PathBuf::from(name)
}

pub fn is_valid_label(label: &str) -> bool {
    label.len() == LABEL_LENGTH
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

#[derive(Debug, Clone)]
pub struct TlsStorage {
    dir: PathBuf,
}

impl TlsStorage {
    pub fn new(dir: PathBuf) -> Self {
        TlsStorage { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn ensure_dir(&self) -> Result<(), String> {
        if !self.dir.exists() {
            create_private_dir(&self.dir)?;
        }
        enforce_private_dir_mode(&self.dir)?;
        Ok(())
    }

    pub fn enrolment_path(&self) -> PathBuf {
        self.dir.join(ENROLMENT_FILE)
    }

    pub fn account_key_path(&self) -> PathBuf {
        self.dir.join(ACCOUNT_KEY_FILE)
    }

    pub fn cert_path(&self) -> PathBuf {
        self.dir.join(CERT_FILE)
    }

    pub fn key_path(&self) -> PathBuf {
        self.dir.join(KEY_FILE)
    }

    pub fn meta_path(&self) -> PathBuf {
        self.dir.join(META_FILE)
    }

    pub fn write_enrolment(&self, enrolment: &EnrolmentState) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(enrolment)
            .map_err(|failure| format!("cannot encode enrolment state: {failure}"))?;
        self.write_private_file(&self.enrolment_path(), &bytes)
    }

    pub fn read_enrolment(&self) -> Result<Option<EnrolmentState>, String> {
        let path = self.enrolment_path();
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)
            .map_err(|failure| format!("cannot read {}: {failure}", path.display()))?;
        let state: EnrolmentState = serde_json::from_str(&text)
            .map_err(|failure| format!("cannot parse {}: {failure}", path.display()))?;
        Ok(Some(state))
    }

    pub fn write_account_key(&self, pem: &str) -> Result<(), String> {
        self.write_private_file(&self.account_key_path(), pem.as_bytes())
    }

    pub fn read_account_key(&self) -> Result<Option<String>, String> {
        let path = self.account_key_path();
        if !path.exists() {
            return Ok(None);
        }
        fs::read_to_string(&path)
            .map(Some)
            .map_err(|failure| format!("cannot read {}: {failure}", path.display()))
    }

    pub fn write_cert_and_key(&self, cert_pem: &str, key_pem: &str) -> Result<(), String> {
        self.write_private_file(&self.cert_path(), cert_pem.as_bytes())?;
        self.write_private_file(&self.key_path(), key_pem.as_bytes())
    }

    pub fn read_cert_pem(&self) -> Result<Option<String>, String> {
        let path = self.cert_path();
        if !path.exists() {
            return Ok(None);
        }
        fs::read_to_string(&path)
            .map(Some)
            .map_err(|failure| format!("cannot read {}: {failure}", path.display()))
    }

    pub fn read_key_pem(&self) -> Result<Option<String>, String> {
        let path = self.key_path();
        if !path.exists() {
            return Ok(None);
        }
        fs::read_to_string(&path)
            .map(Some)
            .map_err(|failure| format!("cannot read {}: {failure}", path.display()))
    }

    pub fn write_meta(&self, meta: &CertMetadata) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|failure| format!("cannot encode certificate metadata: {failure}"))?;
        self.write_private_file(&self.meta_path(), &bytes)
    }

    pub fn read_meta(&self) -> Result<Option<CertMetadata>, String> {
        let path = self.meta_path();
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)
            .map_err(|failure| format!("cannot read {}: {failure}", path.display()))?;
        let meta: CertMetadata = serde_json::from_str(&text)
            .map_err(|failure| format!("cannot parse {}: {failure}", path.display()))?;
        Ok(Some(meta))
    }

    pub fn load_certified_key(&self) -> Result<Arc<CertifiedKey>, String> {
        let cert_pem = self
            .read_cert_pem()?
            .ok_or_else(|| format!("missing certificate file {}", self.cert_path().display()))?;
        let key_pem = self
            .read_key_pem()?
            .ok_or_else(|| format!("missing private key file {}", self.key_path().display()))?;
        parse_certified_key(&cert_pem, &key_pem)
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        self.ensure_dir()?;
        let mut staged_name = path.as_os_str().to_os_string();
        staged_name.push(STAGED_SUFFIX);
        let staged = PathBuf::from(staged_name);
        let _ = fs::remove_file(&staged);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        restrict_file_to_owner(&mut options);
        let failed =
            |failure: std::io::Error| format!("cannot write {}: {failure}", path.display());
        let mut file = options.open(&staged).map_err(failed)?;
        file.write_all(bytes).map_err(failed)?;
        file.sync_all().map_err(failed)?;
        fs::rename(&staged, path).map_err(failed)
    }
}

pub fn parse_certified_key(cert_pem: &str, key_pem: &str) -> Result<Arc<CertifiedKey>, String> {
    let mut cert_reader = BufReader::new(cert_pem.as_bytes());
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|failure| format!("cannot parse certificate PEM: {failure}"))?;
    if certs.is_empty() {
        return Err("certificate PEM contains no certificates".into());
    }
    let mut key_reader = BufReader::new(key_pem.as_bytes());
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|failure| format!("cannot parse private key PEM: {failure}"))?
        .ok_or_else(|| "private key PEM contains no private key".to_string())?;
    let signing_key = rustls::crypto::ring::sign::any_supported_type(&key)
        .map_err(|failure| format!("unsupported TLS private key: {failure}"))?;
    Ok(Arc::new(CertifiedKey::new(certs, signing_key)))
}

pub fn extract_cert_serial_hex(der: &[u8]) -> Option<String> {
    let (_, cert_body) = read_der_tlv(der, 0x30)?;
    let (_, tbs_body) = read_der_tlv(cert_body, 0x30)?;
    let rest = if tbs_body.first() == Some(&0xa0) {
        let (consumed, _) = read_der_tlv(tbs_body, 0xa0)?;
        &tbs_body[consumed..]
    } else {
        tbs_body
    };
    let (_, serial_bytes) = read_der_tlv(rest, 0x02)?;
    let trimmed = match serial_bytes {
        [0x00, tail @ ..] if !tail.is_empty() => tail,
        other => other,
    };
    Some(trimmed.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn read_der_tlv(input: &[u8], expected_tag: u8) -> Option<(usize, &[u8])> {
    let (&tag, rest) = input.split_first()?;
    if tag != expected_tag {
        return None;
    }
    let (&len_byte, after_len) = rest.split_first()?;
    let (length, header_len) = if len_byte & 0x80 == 0 {
        (usize::from(len_byte), 2)
    } else {
        let num_bytes = usize::from(len_byte & 0x7f);
        if num_bytes == 0 || num_bytes > 4 || after_len.len() < num_bytes {
            return None;
        }
        let mut length = 0usize;
        for &byte in &after_len[..num_bytes] {
            length = (length << 8) | usize::from(byte);
        }
        (length, 2 + num_bytes)
    };
    let end = header_len.checked_add(length)?;
    if end > input.len() {
        return None;
    }
    Some((end, &input[header_len..end]))
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(path)
        .map_err(|failure| format!("cannot create {}: {failure}", path.display()))
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|failure| format!("cannot create {}: {failure}", path.display()))
}

#[cfg(unix)]
fn enforce_private_dir_mode(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|failure| format!("cannot set permissions on {}: {failure}", path.display()))
}

#[cfg(not(unix))]
fn enforce_private_dir_mode(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn restrict_file_to_owner(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn restrict_file_to_owner(_options: &mut OpenOptions) {}
