use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{HeaderName, HeaderValue};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};

use crate::test_peer::PeerOverride;

pub const FALLBACK_BANNER: &str = "Office traffic is unencrypted until the internet returns.";
pub const FALLBACK_HEADER_NAME: &str = "x-prakari-tls-fallback";
pub const FALLBACK_HEADER_VALUE: &str = "unencrypted";

#[derive(Clone)]
pub struct LanRedirectConfig {
    pub hostname: String,
    pub https_port: u16,
    pub self_check_ok: Arc<AtomicBool>,
    pub peer_override: Option<PeerOverride>,
}

pub fn wrap_plain_http(app: Router, config: LanRedirectConfig) -> Router {
    app.layer(middleware::from_fn_with_state(config, lan_redirect_layer))
}

fn peer_ip_of(request: &Request, peer_override: Option<&PeerOverride>) -> IpAddr {
    if let Some(override_store) = peer_override
        && let Some(ip) = override_store.get()
    {
        return ip;
    }
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn redirect_location(hostname: &str, https_port: u16, request: &Request) -> String {
    let raw = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let path_and_query = if raw.starts_with('/') { raw } else { "/" };
    if https_port == 443 {
        format!("https://{hostname}{path_and_query}")
    } else {
        format!("https://{hostname}:{https_port}{path_and_query}")
    }
}

async fn lan_redirect_layer(
    State(config): State<LanRedirectConfig>,
    request: Request,
    next: Next,
) -> Response {
    let peer_ip = peer_ip_of(&request, config.peer_override.as_ref());
    if peer_ip.is_loopback() {
        return next.run(request).await;
    }
    if config.self_check_ok.load(Ordering::SeqCst) {
        let location = redirect_location(&config.hostname, config.https_port, &request);
        let mut response = StatusCode::FOUND.into_response();
        if let Ok(value) = HeaderValue::from_str(&location) {
            response.headers_mut().insert(header::LOCATION, value);
        }
        return response;
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        HeaderName::from_static(FALLBACK_HEADER_NAME),
        HeaderValue::from_static(FALLBACK_HEADER_VALUE),
    );
    response
}
