use std::fmt;
use std::future::Future;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use hyper::Request;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use rustls::ServerConfig;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower::Service;

use crate::tls::storage::{TlsStorage, parse_certified_key};

pub struct LiveCertResolver {
    current: RwLock<Arc<CertifiedKey>>,
}

impl fmt::Debug for LiveCertResolver {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("LiveCertResolver").finish()
    }
}

impl LiveCertResolver {
    pub fn new(certified_key: Arc<CertifiedKey>) -> Self {
        LiveCertResolver {
            current: RwLock::new(certified_key),
        }
    }

    pub fn from_pem(cert_pem: &str, key_pem: &str) -> Result<Self, String> {
        Ok(Self::new(parse_certified_key(cert_pem, key_pem)?))
    }

    pub fn from_storage(storage: &TlsStorage) -> Result<Self, String> {
        Ok(Self::new(storage.load_certified_key()?))
    }

    pub fn swap(&self, certified_key: Arc<CertifiedKey>) {
        let mut guard = self
            .current
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = certified_key;
    }

    pub fn reload_from_pem(&self, cert_pem: &str, key_pem: &str) -> Result<(), String> {
        let certified_key = parse_certified_key(cert_pem, key_pem)?;
        self.swap(certified_key);
        Ok(())
    }

    pub fn reload_from_storage(&self, storage: &TlsStorage) -> Result<(), String> {
        let certified_key = storage.load_certified_key()?;
        self.swap(certified_key);
        Ok(())
    }

    pub fn server_config(resolver: Arc<Self>) -> Result<Arc<ServerConfig>, String> {
        let mut config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|failure| format!("cannot configure TLS versions: {failure}"))?
                .with_no_client_auth()
                .with_cert_resolver(resolver);
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}

impl ResolvesServerCert for LiveCertResolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let guard = self
            .current
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        Some(Arc::clone(&guard))
    }
}

pub const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
pub const HTTP1_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn serve_https(
    listener: TcpListener,
    resolver: Arc<LiveCertResolver>,
    app: Router,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<(), String> {
    serve_https_with_timeouts(
        listener,
        resolver,
        app,
        stop,
        TLS_HANDSHAKE_TIMEOUT,
        HTTP1_HEADER_READ_TIMEOUT,
    )
    .await
}

pub async fn serve_https_with_timeouts(
    listener: TcpListener,
    resolver: Arc<LiveCertResolver>,
    app: Router,
    stop: impl Future<Output = ()> + Send + 'static,
    handshake_timeout: Duration,
    header_read_timeout: Duration,
) -> Result<(), String> {
    let config = LiveCertResolver::server_config(resolver)?;
    let acceptor = TlsAcceptor::from(config);
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = &mut stop => {
                break;
            }
            accepted = listener.accept() => {
                let (tcp_stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(failure) => {
                        eprintln!("https accept error: {failure}");
                        continue;
                    }
                };
                let _ = tcp_stream.set_nodelay(true);
                let acceptor = acceptor.clone();
                let app = app.clone();
                tokio::spawn(async move {
                    let tls_stream = match tokio::time::timeout(
                        handshake_timeout,
                        acceptor.accept(tcp_stream),
                    )
                    .await
                    {
                        Ok(Ok(stream)) => stream,
                        Ok(Err(_)) | Err(_) => return,
                    };
                    let io = TokioIo::new(tls_stream);
                    let service = service_fn(move |request: Request<Incoming>| {
                        let mut router = app.clone();
                        let mut mapped = request.map(Body::new);
                        mapped.extensions_mut().insert(ConnectInfo(peer_addr));
                        async move { router.call(mapped).await }
                    });
                    let mut builder = Builder::new(TokioExecutor::new());
                    builder
                        .http1()
                        .timer(TokioTimer::new())
                        .header_read_timeout(header_read_timeout);
                    builder.http2().timer(TokioTimer::new());
                    let _ = builder.serve_connection(io, service).await;
                });
            }
        }
    }
    Ok(())
}
