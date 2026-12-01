use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode, Uri, header};
use hyper_util::rt::TokioIo;
use prakari::ids::fill_random_bytes;
use prakari::sha256::sha256_hex;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::managed_backup::{hex_encode, hmac_sha256};

const IF_NONE_MATCH_HEADER: &str = "if-none-match";
const AMZ_DATE_HEADER: &str = "x-amz-date";
const AMZ_CONTENT_SHA256_HEADER: &str = "x-amz-content-sha256";
const STAGED_PREFIX: &str = ".prk-stage-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BucketCredential {
    OfficeWriteOnly,
    OperatorFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BucketError {
    AlreadyExists(String),
    DeleteForbidden(String),
    ReadForbidden(String),
    NotFound(String),
    InvalidKey(String),
    Io(String),
    Http { status: u16, body: String },
    Transport(String),
}

impl fmt::Display for BucketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BucketError::AlreadyExists(key) => write!(formatter, "object already exists: {key}"),
            BucketError::DeleteForbidden(key) => {
                write!(
                    formatter,
                    "delete forbidden for write-only credential: {key}"
                )
            }
            BucketError::ReadForbidden(key) => {
                write!(formatter, "read forbidden for write-only credential: {key}")
            }
            BucketError::NotFound(key) => write!(formatter, "object not found: {key}"),
            BucketError::InvalidKey(key) => write!(formatter, "invalid bucket object key: {key}"),
            BucketError::Io(detail) => write!(formatter, "bucket I/O error: {detail}"),
            BucketError::Http { status, body } => {
                write!(formatter, "bucket HTTP {status}: {body}")
            }
            BucketError::Transport(detail) => write!(formatter, "bucket transport error: {detail}"),
        }
    }
}

pub trait WriteOnlyBucket: Send + Sync {
    fn put_object_once(&self, key: &str, bytes: &[u8]) -> Result<(), BucketError>;
}

pub trait OperatorBucket: WriteOnlyBucket {
    fn get_object(&self, key: &str) -> Result<Vec<u8>, BucketError>;
    fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, BucketError>;
    fn delete_object(&self, key: &str) -> Result<(), BucketError>;
}

pub fn validate_object_key(key: &str) -> Result<(), BucketError> {
    if key.is_empty()
        || key.starts_with('/')
        || key.ends_with('/')
        || key.contains('\\')
        || key.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(BucketError::InvalidKey(key.to_string()));
    }
    for segment in key.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(BucketError::InvalidKey(key.to_string()));
        }
        if segment.starts_with(STAGED_PREFIX) {
            return Err(BucketError::InvalidKey(key.to_string()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct LocalDirectoryBucket {
    root: PathBuf,
    credential: BucketCredential,
}

impl LocalDirectoryBucket {
    pub fn office_write_only(root: PathBuf) -> Self {
        LocalDirectoryBucket {
            root,
            credential: BucketCredential::OfficeWriteOnly,
        }
    }

    pub fn operator(root: PathBuf) -> Self {
        LocalDirectoryBucket {
            root,
            credential: BucketCredential::OperatorFull,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn credential(&self) -> BucketCredential {
        self.credential
    }

    fn resolve_key(&self, key: &str) -> Result<PathBuf, BucketError> {
        validate_object_key(key)?;
        let mut path = self.root.clone();
        for segment in key.split('/') {
            path.push(segment);
        }
        Ok(path)
    }
}

impl WriteOnlyBucket for LocalDirectoryBucket {
    fn put_object_once(&self, key: &str, bytes: &[u8]) -> Result<(), BucketError> {
        let dest = self.resolve_key(key)?;
        if dest.exists() {
            return Err(BucketError::AlreadyExists(key.to_string()));
        }
        let parent = dest
            .parent()
            .ok_or_else(|| BucketError::InvalidKey(key.to_string()))?;
        fs::create_dir_all(parent).map_err(|failure| BucketError::Io(failure.to_string()))?;
        let mut nonce = [0u8; 8];
        fill_random_bytes(&mut nonce).map_err(|failure| BucketError::Io(failure.to_string()))?;
        let staged = parent.join(format!("{STAGED_PREFIX}{}", hex_encode(&nonce)));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .map_err(|failure| BucketError::Io(failure.to_string()))?;
        if let Err(failure) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&staged);
            return Err(BucketError::Io(failure.to_string()));
        }
        drop(file);
        match fs::hard_link(&staged, &dest) {
            Ok(()) => {
                let _ = fs::remove_file(&staged);
                Ok(())
            }
            Err(failure) if failure.kind() == ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&staged);
                Err(BucketError::AlreadyExists(key.to_string()))
            }
            Err(failure) => {
                let _ = fs::remove_file(&staged);
                Err(BucketError::Io(failure.to_string()))
            }
        }
    }
}

impl OperatorBucket for LocalDirectoryBucket {
    fn get_object(&self, key: &str) -> Result<Vec<u8>, BucketError> {
        if self.credential != BucketCredential::OperatorFull {
            return Err(BucketError::ReadForbidden(key.to_string()));
        }
        let path = self.resolve_key(key)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(bytes),
            Err(failure) if failure.kind() == ErrorKind::NotFound => {
                Err(BucketError::NotFound(key.to_string()))
            }
            Err(failure) => Err(BucketError::Io(failure.to_string())),
        }
    }

    fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, BucketError> {
        if self.credential != BucketCredential::OperatorFull {
            return Err(BucketError::ReadForbidden(prefix.to_string()));
        }
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        collect_local_keys(&self.root, &self.root, prefix, &mut found)?;
        found.sort();
        Ok(found)
    }

    fn delete_object(&self, key: &str) -> Result<(), BucketError> {
        if self.credential != BucketCredential::OperatorFull {
            return Err(BucketError::DeleteForbidden(key.to_string()));
        }
        let path = self.resolve_key(key)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(failure) if failure.kind() == ErrorKind::NotFound => {
                Err(BucketError::NotFound(key.to_string()))
            }
            Err(failure) => Err(BucketError::Io(failure.to_string())),
        }
    }
}

fn collect_local_keys(
    root: &Path,
    dir: &Path,
    prefix: &str,
    out: &mut Vec<String>,
) -> Result<(), BucketError> {
    let entries = fs::read_dir(dir).map_err(|failure| BucketError::Io(failure.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|failure| BucketError::Io(failure.to_string()))?;
        let path = entry.path();
        let file_name = entry.file_name();
        if file_name
            .to_str()
            .is_some_and(|name| name.starts_with(STAGED_PREFIX))
        {
            continue;
        }
        let meta =
            fs::symlink_metadata(&path).map_err(|failure| BucketError::Io(failure.to_string()))?;
        if meta.is_dir() {
            collect_local_keys(root, &path, prefix, out)?;
        } else if meta.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|failure| BucketError::Io(failure.to_string()))?;
            let normalized = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if normalized.starts_with(prefix) {
                out.push(normalized);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct S3BucketConfig {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub credential: BucketCredential,
}

#[derive(Debug, Clone)]
pub struct S3CompatibleBucket {
    config: S3BucketConfig,
}

impl S3CompatibleBucket {
    pub fn office_write_only(mut config: S3BucketConfig) -> Self {
        config.credential = BucketCredential::OfficeWriteOnly;
        S3CompatibleBucket { config }
    }

    pub fn operator(mut config: S3BucketConfig) -> Self {
        config.credential = BucketCredential::OperatorFull;
        S3CompatibleBucket { config }
    }

    pub fn credential(&self) -> BucketCredential {
        self.config.credential
    }

    pub async fn put_object_once_async(&self, key: &str, bytes: &[u8]) -> Result<(), BucketError> {
        validate_object_key(key)?;
        let (status, body) = self
            .signed_request(Method::PUT, key, Some(bytes), true)
            .await?;
        match status {
            StatusCode::OK | StatusCode::CREATED | StatusCode::NO_CONTENT => Ok(()),
            StatusCode::PRECONDITION_FAILED | StatusCode::CONFLICT => {
                Err(BucketError::AlreadyExists(key.to_string()))
            }
            other => Err(BucketError::Http {
                status: other.as_u16(),
                body: String::from_utf8_lossy(&body).into_owned(),
            }),
        }
    }

    pub async fn get_object_async(&self, key: &str) -> Result<Vec<u8>, BucketError> {
        validate_object_key(key)?;
        if self.config.credential != BucketCredential::OperatorFull {
            return Err(BucketError::ReadForbidden(key.to_string()));
        }
        let (status, body) = self.signed_request(Method::GET, key, None, false).await?;
        match status {
            StatusCode::OK => Ok(body),
            StatusCode::NOT_FOUND => Err(BucketError::NotFound(key.to_string())),
            StatusCode::FORBIDDEN => Err(BucketError::ReadForbidden(key.to_string())),
            other => Err(BucketError::Http {
                status: other.as_u16(),
                body: String::from_utf8_lossy(&body).into_owned(),
            }),
        }
    }

    pub async fn delete_object_async(&self, key: &str) -> Result<(), BucketError> {
        validate_object_key(key)?;
        if self.config.credential != BucketCredential::OperatorFull {
            return Err(BucketError::DeleteForbidden(key.to_string()));
        }
        let (status, body) = self
            .signed_request(Method::DELETE, key, None, false)
            .await?;
        match status {
            StatusCode::OK | StatusCode::NO_CONTENT => Ok(()),
            StatusCode::NOT_FOUND => Err(BucketError::NotFound(key.to_string())),
            StatusCode::FORBIDDEN => Err(BucketError::DeleteForbidden(key.to_string())),
            other => Err(BucketError::Http {
                status: other.as_u16(),
                body: String::from_utf8_lossy(&body).into_owned(),
            }),
        }
    }

    async fn signed_request(
        &self,
        method: Method,
        key: &str,
        body: Option<&[u8]>,
        if_none_match: bool,
    ) -> Result<(StatusCode, Vec<u8>), BucketError> {
        let base = self.config.endpoint.trim_end_matches('/');
        let encoded_key = encode_s3_path(key);
        let canonical_uri = format!(
            "/{}/{}",
            encode_s3_segment(&self.config.bucket),
            encoded_key
        );
        let full_url = format!("{base}{canonical_uri}");
        let uri: Uri = full_url.parse().map_err(|failure| {
            BucketError::Transport(format!("invalid S3 url {full_url}: {failure}"))
        })?;
        let scheme = uri.scheme_str().unwrap_or("https");
        let host = uri
            .host()
            .ok_or_else(|| BucketError::Transport(format!("missing host in S3 url {full_url}")))?
            .to_string();
        let port = uri.port_u16().unwrap_or(match scheme {
            "http" => 80,
            _ => 443,
        });
        let host_header = match uri.port_u16() {
            Some(explicit) => format!("{host}:{explicit}"),
            None => host.clone(),
        };

        let payload_bytes = body.unwrap_or(&[]);
        let payload_hash = sha256_hex(payload_bytes);
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();

        let authorization = build_sigv4_authorization(
            &method,
            &canonical_uri,
            &host_header,
            &amz_date,
            &date_stamp,
            &payload_hash,
            if_none_match,
            &self.config,
        );

        let mut builder = Request::builder()
            .method(method)
            .uri(&canonical_uri)
            .header(header::HOST, &host_header)
            .header(AMZ_DATE_HEADER, &amz_date)
            .header(AMZ_CONTENT_SHA256_HEADER, &payload_hash)
            .header(header::AUTHORIZATION, authorization);
        if if_none_match {
            builder = builder.header(IF_NONE_MATCH_HEADER, "*");
        }
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/octet-stream");
        }
        let request = builder
            .body(Full::new(Bytes::copy_from_slice(payload_bytes)))
            .map_err(|failure| {
                BucketError::Transport(format!("cannot build S3 request: {failure}"))
            })?;

        send_http_request(scheme, &host, port, request).await
    }
}

impl WriteOnlyBucket for S3CompatibleBucket {
    fn put_object_once(&self, key: &str, bytes: &[u8]) -> Result<(), BucketError> {
        let bucket = self.clone();
        let key_owned = key.to_string();
        let bytes_owned = bytes.to_vec();
        run_blocking_future(
            async move { bucket.put_object_once_async(&key_owned, &bytes_owned).await },
        )
    }
}

impl OperatorBucket for S3CompatibleBucket {
    fn get_object(&self, key: &str) -> Result<Vec<u8>, BucketError> {
        let bucket = self.clone();
        let key_owned = key.to_string();
        run_blocking_future(async move { bucket.get_object_async(&key_owned).await })
    }

    fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, BucketError> {
        if self.config.credential != BucketCredential::OperatorFull {
            return Err(BucketError::ReadForbidden(prefix.to_string()));
        }
        Err(BucketError::Transport(
            "S3 list_prefix is performed by operator tooling via S3 ListObjectsV2".to_string(),
        ))
    }

    fn delete_object(&self, key: &str) -> Result<(), BucketError> {
        let bucket = self.clone();
        let key_owned = key.to_string();
        run_blocking_future(async move { bucket.delete_object_async(&key_owned).await })
    }
}

fn run_blocking_future<T, F>(future: F) -> Result<T, BucketError>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T, BucketError>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|failure| BucketError::Transport(failure.to_string()))?;
            runtime.block_on(future)
        })
        .join()
        .map_err(|_| BucketError::Transport("S3 worker thread panicked".to_string()))?
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|failure| BucketError::Transport(failure.to_string()))?;
        runtime.block_on(future)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sigv4_authorization(
    method: &Method,
    canonical_uri: &str,
    host_header: &str,
    amz_date: &str,
    date_stamp: &str,
    payload_hash: &str,
    if_none_match: bool,
    config: &S3BucketConfig,
) -> String {
    let mut header_pairs = vec![
        ("host", host_header),
        (AMZ_CONTENT_SHA256_HEADER, payload_hash),
        (AMZ_DATE_HEADER, amz_date),
    ];
    if if_none_match {
        header_pairs.push((IF_NONE_MATCH_HEADER, "*"));
    }
    header_pairs.sort_by_key(|(name, _)| *name);

    let canonical_headers: String = header_pairs
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers: String = header_pairs
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{}\n{}\n\n{}\n{}\n{}",
        method.as_str(),
        canonical_uri,
        canonical_headers,
        signed_headers,
        payload_hash
    );
    let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", config.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_sha256(
        format!("AWS4{}", config.secret_access_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, config.region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_encode(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        config.access_key_id
    )
}

fn encode_s3_path(key: &str) -> String {
    key.split('/')
        .map(encode_s3_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_s3_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

async fn send_http_request(
    scheme: &str,
    host: &str,
    port: u16,
    request: Request<Full<Bytes>>,
) -> Result<(StatusCode, Vec<u8>), BucketError> {
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|failure| BucketError::Transport(format!("connect {host}:{port}: {failure}")))?;
    if scheme == "http" {
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tcp))
            .await
            .map_err(|failure| BucketError::Transport(format!("http handshake: {failure}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = sender
            .send_request(request)
            .await
            .map_err(|failure| BucketError::Transport(format!("http request: {failure}")))?;
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|failure| BucketError::Transport(format!("read response: {failure}")))?;
        Ok((status, body.to_bytes().to_vec()))
    } else {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let tls_config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|failure| BucketError::Transport(format!("tls config: {failure}")))?
                .with_root_certificates(roots)
                .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(tls_config));
        let server_name = ServerName::try_from(host.to_string()).map_err(|failure| {
            BucketError::Transport(format!("invalid server name {host}: {failure}"))
        })?;
        let tls_stream = connector
            .connect(server_name, tcp)
            .await
            .map_err(|failure| {
                BucketError::Transport(format!("tls handshake {host}: {failure}"))
            })?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .map_err(|failure| BucketError::Transport(format!("https handshake: {failure}")))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = sender
            .send_request(request)
            .await
            .map_err(|failure| BucketError::Transport(format!("https request: {failure}")))?;
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|failure| BucketError::Transport(format!("read response: {failure}")))?;
        Ok((status, body.to_bytes().to_vec()))
    }
}
