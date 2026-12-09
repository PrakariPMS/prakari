use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex};

use api::admin::{self, Command};
use api::app::{AppState, Mode, router};
use api::startup;
use api::tls::acme::{
    AcmeChallenge, AcmeClient, AcmeError, CertificateManager, IssuedCertificate, RenewalOutcome,
};
use api::tls::dns::{
    BoxFuture, DnsError, EnrolmentResponse, HttpPrakariDnsClient, PrakariDnsClient,
    is_private_lan_ip,
};
use api::tls::listener::{LiveCertResolver, serve_https, serve_https_with_timeouts};
use api::tls::rebind::{DnsLookup, RebindCheck, check_dns_rebind, self_check_local};
use api::tls::redirect::{
    FALLBACK_BANNER, FALLBACK_HEADER_NAME, FALLBACK_HEADER_VALUE, LanRedirectConfig,
    wrap_plain_http,
};
use api::tls::storage::{
    RenewalFailureKind, TlsStorage, default_tls_dir, extract_cert_serial_hex, is_valid_label,
};
use api::tls::{TlsClock, TlsRuntime};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::routing::{post, put};
use axum::{Json, response::IntoResponse};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};
use http_body_util::{BodyExt, Empty};
use hyper::body::Bytes;
use hyper_util::rt::TokioIo;
use prakari::sha256::sha256_hex;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType, SerialNumber,
};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;
use tower::ServiceExt;

const TEST_DOMAIN: &str = "prakari-test.example";
const TEST_ACCOUNT_KEY: &str =
    "-----BEGIN PRIVATE KEY-----\nTEST-ACCOUNT-KEY\n-----END PRIVATE KEY-----\n";

fn utc(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, min, sec)
        .unwrap()
}

#[derive(Default)]
struct FakeDnsState {
    enrolment_code_hashes: BTreeSet<String>,
    offices: BTreeMap<String, FakeOfficeDns>,
    next_index: usize,
    txt_set_calls: usize,
    txt_remove_calls: usize,
}

#[derive(Clone)]
struct FakeOfficeDns {
    token_hash: String,
    lan_ip: Option<IpAddr>,
    txt_value: Option<String>,
}

#[derive(Clone)]
struct FakePrakariDns {
    domain: String,
    state: Arc<Mutex<FakeDnsState>>,
}

impl FakePrakariDns {
    fn new(domain: &str) -> Self {
        FakePrakariDns {
            domain: domain.to_string(),
            state: Arc::new(Mutex::new(FakeDnsState::default())),
        }
    }

    fn provision_code(&self, code: &str) {
        self.state
            .lock()
            .unwrap()
            .enrolment_code_hashes
            .insert(sha256_hex(code.as_bytes()));
    }

    fn current_ip(&self, label: &str) -> Option<IpAddr> {
        self.state
            .lock()
            .unwrap()
            .offices
            .get(label)
            .and_then(|office| office.lan_ip)
    }

    fn current_txt(&self, label: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .offices
            .get(label)
            .and_then(|office| office.txt_value.clone())
    }

    fn txt_counts(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap();
        (state.txt_set_calls, state.txt_remove_calls)
    }

    fn verify_office<'a>(
        state: &'a mut FakeDnsState,
        label: &str,
        token: &str,
    ) -> Result<&'a mut FakeOfficeDns, DnsError> {
        if !is_valid_label(label) {
            return Err(DnsError::InvalidLabel(label.to_string()));
        }
        let offered_hash = sha256_hex(token.as_bytes());
        let office = state.offices.get_mut(label).ok_or(DnsError::Unauthorized)?;
        if office.token_hash != offered_hash {
            return Err(DnsError::Unauthorized);
        }
        Ok(office)
    }
}

impl PrakariDnsClient for FakePrakariDns {
    fn enrol<'a>(
        &'a self,
        enrolment_code: &'a str,
    ) -> BoxFuture<'a, Result<EnrolmentResponse, DnsError>> {
        Box::pin(async move {
            let code_hash = sha256_hex(enrolment_code.as_bytes());
            let mut state = self.state.lock().unwrap();
            if !state.enrolment_code_hashes.remove(&code_hash) {
                return Err(DnsError::Unauthorized);
            }
            let labels = ["k7m4p2q3", "r3v6w5x2", "z6n7b4c5"];
            let index = state.next_index;
            state.next_index += 1;
            let label = labels[index % labels.len()].to_string();
            let credential = sha256_hex(format!("cred-{label}-{index}").as_bytes());
            let token_hash = sha256_hex(credential.as_bytes());
            let hostname = format!("{label}.lan.{}", self.domain);
            state.offices.insert(
                label.clone(),
                FakeOfficeDns {
                    token_hash,
                    lan_ip: None,
                    txt_value: None,
                },
            );
            Ok(EnrolmentResponse {
                label,
                domain: self.domain.clone(),
                hostname,
                credential,
            })
        })
    }

    fn set_a_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        ip: IpAddr,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            if !is_private_lan_ip(ip) {
                return Err(DnsError::InvalidPrivateIp(ip));
            }
            let mut state = self.state.lock().unwrap();
            let office = Self::verify_office(&mut state, label, token)?;
            office.lan_ip = Some(ip);
            Ok(())
        })
    }

    fn set_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            let office = Self::verify_office(&mut state, label, token)?;
            office.txt_value = Some(value.to_string());
            state.txt_set_calls += 1;
            Ok(())
        })
    }

    fn remove_txt_record<'a>(
        &'a self,
        label: &'a str,
        token: &'a str,
    ) -> BoxFuture<'a, Result<(), DnsError>> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            let office = Self::verify_office(&mut state, label, token)?;
            office.txt_value = None;
            state.txt_remove_calls += 1;
            Ok(())
        })
    }
}

struct FakeAcmeState {
    next_serial: u64,
    lifetime_days: i64,
    next_error: Option<AcmeError>,
    ari_window_start: Option<NaiveDateTime>,
}

struct FakeAcmeInner {
    ca_cert: Certificate,
    ca_key: KeyPair,
    dns: FakePrakariDns,
    clock: TlsClock,
    state: Mutex<FakeAcmeState>,
}

#[derive(Clone)]
struct FakeAcme(Arc<FakeAcmeInner>);

impl FakeAcme {
    fn new(dns: FakePrakariDns, clock: TlsClock, lifetime_days: i64) -> Self {
        let mut ca_params = CertificateParams::new(Vec::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        ca_params
            .distinguished_name
            .push(DnType::CommonName, "Prakari Test CA");
        let ca_key = KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        FakeAcme(Arc::new(FakeAcmeInner {
            ca_cert,
            ca_key,
            dns,
            clock,
            state: Mutex::new(FakeAcmeState {
                next_serial: 0x1001,
                lifetime_days,
                next_error: None,
                ari_window_start: None,
            }),
        }))
    }

    fn ca_der(&self) -> CertificateDer<'static> {
        self.0.ca_cert.der().clone()
    }

    fn set_next_error(&self, error: Option<AcmeError>) {
        self.0.state.lock().unwrap().next_error = error;
    }

    fn set_ari_window(&self, start: Option<NaiveDateTime>) {
        self.0.state.lock().unwrap().ari_window_start = start;
    }
}

impl AcmeClient for FakeAcme {
    fn begin_dns01_order<'a>(
        &'a self,
        _account_key_pem: &'a str,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<AcmeChallenge, AcmeError>> {
        Box::pin(async move {
            let mut state = self.0.state.lock().unwrap();
            if let Some(error) = state.next_error.take() {
                return Err(error);
            }
            let order_id = format!("order-{}", state.next_serial);
            let txt_value = format!("dns01-token-{}-{}", hostname, state.next_serial);
            Ok(AcmeChallenge {
                order_id,
                txt_value,
            })
        })
    }

    fn finalize_dns01_order<'a>(
        &'a self,
        _account_key_pem: &'a str,
        challenge: &'a AcmeChallenge,
        hostname: &'a str,
    ) -> BoxFuture<'a, Result<IssuedCertificate, AcmeError>> {
        Box::pin(async move {
            let label = hostname.split('.').next().unwrap_or("");
            if self.0.dns.current_txt(label).as_deref() != Some(challenge.txt_value.as_str()) {
                return Err(AcmeError::DnsNotPropagated(
                    "TXT record missing or mismatched".to_string(),
                ));
            }
            let (serial_num, lifetime_days) = {
                let mut state = self.0.state.lock().unwrap();
                let serial = state.next_serial;
                state.next_serial += 1;
                (serial, state.lifetime_days)
            };
            let issued_at = self.0.clock.now_utc();
            let expires_at = issued_at + Duration::days(lifetime_days);
            let mut params = CertificateParams::new(Vec::new()).unwrap();
            params.subject_alt_names = vec![SanType::DnsName(hostname.try_into().unwrap())];
            params.distinguished_name.push(DnType::CommonName, hostname);
            params.serial_number = Some(SerialNumber::from(serial_num));
            params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            let not_before_utc: DateTime<Utc> = Utc::now() - Duration::days(1);
            let not_after_utc: DateTime<Utc> = Utc::now() + Duration::days(365);
            params.not_before = rcgen::date_time_ymd(
                not_before_utc.format("%Y").to_string().parse().unwrap(),
                not_before_utc.format("%m").to_string().parse().unwrap(),
                not_before_utc.format("%d").to_string().parse().unwrap(),
            );
            params.not_after = rcgen::date_time_ymd(
                not_after_utc.format("%Y").to_string().parse().unwrap(),
                not_after_utc.format("%m").to_string().parse().unwrap(),
                not_after_utc.format("%d").to_string().parse().unwrap(),
            );
            let leaf_key = KeyPair::generate().unwrap();
            let leaf_cert = params
                .signed_by(&leaf_key, &self.0.ca_cert, &self.0.ca_key)
                .unwrap();
            let serial_hex = extract_cert_serial_hex(leaf_cert.der().as_ref()).unwrap();
            Ok(IssuedCertificate {
                cert_pem: leaf_cert.pem(),
                key_pem: leaf_key.serialize_pem(),
                issued_at,
                expires_at,
                serial: serial_hex,
                ari_window_start: None,
            })
        })
    }

    fn check_ari<'a>(
        &'a self,
        _cert_pem: &'a str,
    ) -> BoxFuture<'a, Result<Option<NaiveDateTime>, AcmeError>> {
        Box::pin(async move { Ok(self.0.state.lock().unwrap().ari_window_start) })
    }
}

struct FakeLookup {
    system: Mutex<Result<Vec<IpAddr>, String>>,
    public_doh: Mutex<Result<Vec<IpAddr>, String>>,
}

impl FakeLookup {
    fn new(system: Result<Vec<IpAddr>, String>, public_doh: Result<Vec<IpAddr>, String>) -> Self {
        FakeLookup {
            system: Mutex::new(system),
            public_doh: Mutex::new(public_doh),
        }
    }

    fn set_system(&self, value: Result<Vec<IpAddr>, String>) {
        *self.system.lock().unwrap() = value;
    }
}

impl DnsLookup for FakeLookup {
    fn resolve_system<'a>(
        &'a self,
        _hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>> {
        Box::pin(async move { self.system.lock().unwrap().clone() })
    }

    fn resolve_public_doh<'a>(
        &'a self,
        _hostname: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IpAddr>, String>> {
        Box::pin(async move { self.public_doh.lock().unwrap().clone() })
    }
}

async fn https_get(
    addr: SocketAddr,
    hostname: &str,
    path: &str,
    ca_der: CertificateDer<'static>,
) -> (StatusCode, HeaderMap, String, String) {
    let mut roots = RootCertStore::empty();
    roots.add(ca_der).unwrap();
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    let tcp = TcpStream::connect(addr).await.unwrap();
    let server_name = ServerName::try_from(hostname.to_string()).unwrap();
    let tls = connector.connect(server_name, tcp).await.unwrap();
    let peer_serial = {
        let (_, conn) = tls.get_ref();
        let peer_cert = conn.peer_certificates().unwrap().first().unwrap();
        extract_cert_serial_hex(peer_cert.as_ref()).unwrap()
    };
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
        .await
        .unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let request = hyper::Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::HOST, hostname)
        .body(Empty::<Bytes>::new())
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body_bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(body_bytes.to_vec()).unwrap();
    (status, headers, body, peer_serial)
}

#[cfg(unix)]
fn unix_mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn enrolment_permissions_private_ip_validation_lan_ip_sync_and_http_protocol() {
    let temp = crate::common::unique_temp_dir("lan_tls_enrol");
    let db_path = temp.join("office.sqlite");
    let tls_dir = default_tls_dir(&db_path);
    let storage = TlsStorage::new(tls_dir.clone());
    let dns = FakePrakariDns::new(TEST_DOMAIN);
    dns.provision_code("code-office-1");
    dns.provision_code("code-office-2");
    let clock = TlsClock::fixed(utc(2026, 11, 25, 10, 0, 0));
    let acme = FakeAcme::new(dns.clone(), clock.clone(), 90);
    let manager = CertificateManager::new(storage.clone(), dns.clone(), acme.clone(), None, clock);

    let rejected_public = manager
        .enrol(
            "code-office-1",
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            TEST_ACCOUNT_KEY,
        )
        .await;
    assert_eq!(
        rejected_public,
        Err(api::tls::acme::ManagerError::Dns(
            DnsError::InvalidPrivateIp(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)))
        ))
    );

    let initial_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 50, 250));
    let enrolment = manager
        .enrol("code-office-1", initial_ip, TEST_ACCOUNT_KEY)
        .await
        .unwrap();
    assert!(is_valid_label(&enrolment.label));
    assert_eq!(enrolment.label.len(), 8);
    assert_eq!(
        enrolment.hostname,
        format!("{}.lan.{TEST_DOMAIN}", enrolment.label)
    );
    assert_eq!(enrolment.credential_token.len(), 64);
    assert_eq!(dns.current_ip(&enrolment.label), Some(initial_ip));

    let second = dns.enrol("code-office-2").await.unwrap();
    assert_ne!(second.label, enrolment.label);
    assert_eq!(
        dns.set_a_record(
            &second.label,
            &enrolment.credential_token,
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))
        )
        .await,
        Err(DnsError::Unauthorized)
    );

    let issued = manager.issue_or_renew(true).await.unwrap();
    assert!(matches!(issued, RenewalOutcome::Renewed(_)));

    #[cfg(unix)]
    {
        assert_eq!(unix_mode(&tls_dir), 0o700);
        assert_eq!(unix_mode(&storage.enrolment_path()), 0o600);
        assert_eq!(unix_mode(&storage.account_key_path()), 0o600);
        assert_eq!(unix_mode(&storage.cert_path()), 0o600);
        assert_eq!(unix_mode(&storage.key_path()), 0o600);
        assert_eq!(unix_mode(&storage.meta_path()), 0o600);
    }

    for forbidden in [
        IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        "fe80::1".parse::<IpAddr>().unwrap(),
        "ff02::1".parse::<IpAddr>().unwrap(),
        "2001:db8::1".parse::<IpAddr>().unwrap(),
    ] {
        assert!(!is_private_lan_ip(forbidden), "{forbidden}");
        assert!(matches!(
            manager.sync_lan_ip(forbidden).await,
            Err(api::tls::acme::ManagerError::Dns(
                DnsError::InvalidPrivateIp(_)
            ))
        ));
    }

    assert!(!manager.sync_lan_ip(initial_ip).await.unwrap());

    let new_v4 = IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40));
    assert!(manager.sync_lan_ip(new_v4).await.unwrap());
    assert_eq!(dns.current_ip(&enrolment.label), Some(new_v4));
    assert_eq!(
        storage
            .read_enrolment()
            .unwrap()
            .unwrap()
            .last_lan_ip
            .as_deref(),
        Some("10.20.30.40")
    );

    let new_v6_ula: IpAddr = "fd12:3456:789a::50".parse().unwrap();
    assert!(is_private_lan_ip(new_v6_ula));
    assert!(manager.sync_lan_ip(new_v6_ula).await.unwrap());
    assert_eq!(dns.current_ip(&enrolment.label), Some(new_v6_ula));

    let mock_dns = FakePrakariDns::new(TEST_DOMAIN);
    mock_dns.provision_code("http-enrol-code");
    let mock_app = Router::new()
        .route(
            "/v1/enrol",
            post(
                |State(dns): State<FakePrakariDns>, Json(body): Json<Value>| async move {
                    let code = body["enrolment_code"].as_str().unwrap_or("");
                    match dns.enrol(code).await {
                        Ok(reply) => (StatusCode::OK, Json(json!(reply))).into_response(),
                        Err(_) => StatusCode::UNAUTHORIZED.into_response(),
                    }
                },
            ),
        )
        .route(
            "/v1/records/{label}/a",
            put(
                |State(dns): State<FakePrakariDns>,
                 AxumPath(label): AxumPath<String>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    let token = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("");
                    let Ok(ip) = body["ip"].as_str().unwrap_or("").parse::<IpAddr>() else {
                        return StatusCode::BAD_REQUEST.into_response();
                    };
                    match dns.set_a_record(&label, token, ip).await {
                        Ok(()) => (StatusCode::OK, Json(json!({ "ttl": 300 }))).into_response(),
                        Err(DnsError::InvalidPrivateIp(_)) => {
                            StatusCode::BAD_REQUEST.into_response()
                        }
                        Err(DnsError::Unauthorized) => StatusCode::UNAUTHORIZED.into_response(),
                        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                    }
                },
            ),
        )
        .route(
            "/v1/records/{label}/txt",
            put(
                |State(dns): State<FakePrakariDns>,
                 AxumPath(label): AxumPath<String>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    let token = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("");
                    let value = body["value"].as_str().unwrap_or("");
                    match dns.set_txt_record(&label, token, value).await {
                        Ok(()) => (StatusCode::OK, Json(json!({ "ttl": 60 }))).into_response(),
                        Err(DnsError::Unauthorized) => StatusCode::UNAUTHORIZED.into_response(),
                        Err(_) => StatusCode::BAD_REQUEST.into_response(),
                    }
                },
            )
            .delete(
                |State(dns): State<FakePrakariDns>,
                 AxumPath(label): AxumPath<String>,
                 headers: HeaderMap| async move {
                    let token = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("");
                    match dns.remove_txt_record(&label, token).await {
                        Ok(()) => {
                            (StatusCode::OK, Json(json!({ "removed": true }))).into_response()
                        }
                        Err(DnsError::Unauthorized) => StatusCode::UNAUTHORIZED.into_response(),
                        Err(_) => StatusCode::BAD_REQUEST.into_response(),
                    }
                },
            ),
        )
        .with_state(mock_dns.clone());
    let mock_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let mock_server = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_app)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await;
    });
    let http_client = HttpPrakariDnsClient::new(format!("http://{mock_addr}"));
    let enrolled = http_client.enrol("http-enrol-code").await.unwrap();
    assert!(is_valid_label(&enrolled.label));
    assert_eq!(
        http_client.enrol("http-enrol-code").await,
        Err(DnsError::Unauthorized)
    );
    http_client
        .set_a_record(
            &enrolled.label,
            &enrolled.credential,
            IpAddr::V4(Ipv4Addr::new(172, 16, 10, 5)),
        )
        .await
        .unwrap();
    assert_eq!(
        mock_dns.current_ip(&enrolled.label),
        Some(IpAddr::V4(Ipv4Addr::new(172, 16, 10, 5)))
    );
    assert_eq!(
        http_client
            .set_a_record(
                &enrolled.label,
                &enrolled.credential,
                IpAddr::V4(Ipv4Addr::new(8, 8, 4, 4)),
            )
            .await,
        Err(DnsError::InvalidPrivateIp(IpAddr::V4(Ipv4Addr::new(
            8, 8, 4, 4
        ))))
    );
    http_client
        .set_txt_record(&enrolled.label, &enrolled.credential, "challenge-xyz")
        .await
        .unwrap();
    assert_eq!(
        mock_dns.current_txt(&enrolled.label).as_deref(),
        Some("challenge-xyz")
    );
    http_client
        .remove_txt_record(&enrolled.label, &enrolled.credential)
        .await
        .unwrap();
    assert_eq!(mock_dns.current_txt(&enrolled.label), None);
    let _ = stop_tx.send(());
    let _ = mock_server.await;
}

#[tokio::test]
async fn live_https_serving_hot_reloads_on_two_thirds_and_ari_with_no_hsts() {
    let temp = crate::common::unique_temp_dir("lan_tls_hot_reload");
    let storage = TlsStorage::new(temp.join("office.tls"));
    let dns = FakePrakariDns::new(TEST_DOMAIN);
    dns.provision_code("hot-reload-code");
    let start = utc(2026, 11, 25, 0, 0, 0);
    let clock = TlsClock::fixed(start);
    let acme = FakeAcme::new(dns.clone(), clock.clone(), 90);
    let mut manager = CertificateManager::new(
        storage.clone(),
        dns.clone(),
        acme.clone(),
        None,
        clock.clone(),
    );

    let enrolment = manager
        .enrol(
            "hot-reload-code",
            IpAddr::V4(Ipv4Addr::new(192, 168, 50, 250)),
            TEST_ACCOUNT_KEY,
        )
        .await
        .unwrap();
    let initial_meta = match manager.issue_or_renew(true).await.unwrap() {
        RenewalOutcome::Renewed(meta) => meta,
        other => panic!("expected Renewed, got {other:?}"),
    };
    assert_eq!(dns.current_txt(&enrolment.label), None);
    assert_eq!(dns.txt_counts(), (1, 1));

    let resolver = Arc::new(LiveCertResolver::from_storage(&storage).unwrap());
    manager.attach_resolver(Arc::clone(&resolver));

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let https_addr = listener.local_addr().unwrap();
    let runtime = TlsRuntime::with_resolver(
        storage.clone(),
        enrolment.hostname.clone(),
        https_addr.port(),
        Arc::clone(&resolver),
        clock.clone(),
        true,
    );
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo).with_tls(runtime), None);
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        serve_https(listener, resolver, app, async {
            let _ = stop_rx.await;
        })
        .await
        .unwrap();
    });

    let (status, headers, body, serial_1) = https_get(
        https_addr,
        &enrolment.hostname,
        "/api/tls/status",
        acme.ca_der(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::STRICT_TRANSPORT_SECURITY).is_none());
    assert_eq!(serial_1, initial_meta.serial);
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["enabled"], true);
    assert_eq!(payload["hostname"], enrolment.hostname);
    assert_eq!(payload["self_check_ok"], true);
    assert_eq!(payload["fallback_banner"], Value::Null);
    assert_eq!(payload["days_remaining"], 90);
    assert_eq!(payload["renewal_warning"], Value::Null);

    clock.set(start + Duration::days(59));
    assert_eq!(
        manager.issue_or_renew(false).await.unwrap(),
        RenewalOutcome::NotNeeded
    );

    clock.set(start + Duration::days(60));
    let renewed_meta = match manager.issue_or_renew(false).await.unwrap() {
        RenewalOutcome::Renewed(meta) => meta,
        other => panic!("expected Renewed at 2/3 lifetime, got {other:?}"),
    };
    assert_ne!(renewed_meta.serial, initial_meta.serial);
    assert_eq!(dns.current_txt(&enrolment.label), None);
    assert_eq!(dns.txt_counts(), (2, 2));

    let (status_2, headers_2, _, serial_2) = https_get(
        https_addr,
        &enrolment.hostname,
        "/api/tls/status",
        acme.ca_der(),
    )
    .await;
    assert_eq!(status_2, StatusCode::OK);
    assert!(headers_2.get(header::STRICT_TRANSPORT_SECURITY).is_none());
    assert_eq!(serial_2, renewed_meta.serial);
    assert_ne!(serial_2, serial_1);

    let ari_trigger = start + Duration::days(70);
    acme.set_ari_window(Some(ari_trigger));
    clock.set(start + Duration::days(69));
    assert_eq!(
        manager.issue_or_renew(false).await.unwrap(),
        RenewalOutcome::NotNeeded
    );

    clock.set(ari_trigger);
    let ari_meta = match manager.issue_or_renew(false).await.unwrap() {
        RenewalOutcome::Renewed(meta) => meta,
        other => panic!("expected ARI early renewal, got {other:?}"),
    };
    assert_ne!(ari_meta.serial, renewed_meta.serial);
    let (status_3, _, _, serial_3) = https_get(
        https_addr,
        &enrolment.hostname,
        "/api/tls/status",
        acme.ca_der(),
    )
    .await;
    assert_eq!(status_3, StatusCode::OK);
    assert_eq!(serial_3, ari_meta.serial);

    let _ = stop_tx.send(());
    let _ = server_task.await;
}

#[tokio::test]
async fn renewal_failures_enforce_daily_backoff_and_21_day_warning_while_https_keeps_serving() {
    let temp = crate::common::unique_temp_dir("lan_tls_failures");
    let storage = TlsStorage::new(temp.join("office.tls"));
    let dns = FakePrakariDns::new(TEST_DOMAIN);
    dns.provision_code("failure-test-code");
    let start = utc(2026, 11, 25, 0, 0, 0);
    let clock = TlsClock::fixed(start);
    let acme = FakeAcme::new(dns.clone(), clock.clone(), 90);
    let mut manager = CertificateManager::new(
        storage.clone(),
        dns.clone(),
        acme.clone(),
        None,
        clock.clone(),
    );

    let enrolment = manager
        .enrol(
            "failure-test-code",
            IpAddr::V4(Ipv4Addr::new(192, 168, 50, 250)),
            TEST_ACCOUNT_KEY,
        )
        .await
        .unwrap();
    let initial_meta = match manager.issue_or_renew(true).await.unwrap() {
        RenewalOutcome::Renewed(meta) => meta,
        other => panic!("expected Renewed, got {other:?}"),
    };
    let resolver = Arc::new(LiveCertResolver::from_storage(&storage).unwrap());
    manager.attach_resolver(Arc::clone(&resolver));

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let https_addr = listener.local_addr().unwrap();
    let runtime = TlsRuntime::with_resolver(
        storage.clone(),
        enrolment.hostname.clone(),
        https_addr.port(),
        Arc::clone(&resolver),
        clock.clone(),
        true,
    );
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo).with_tls(runtime), None);
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        serve_https(listener, resolver, app, async {
            let _ = stop_rx.await;
        })
        .await
        .unwrap();
    });

    clock.set(start + Duration::days(68));
    acme.set_next_error(Some(AcmeError::ServiceUnreachable(
        "acme directory timeout".to_string(),
    )));
    let failed_1 = manager.issue_or_renew(false).await.unwrap();
    match failed_1 {
        RenewalOutcome::Failed(reason) => {
            assert_eq!(reason.kind, RenewalFailureKind::ServiceUnreachable);
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    assert_eq!(manager.expiry_warning().unwrap(), None);

    clock.set(start + Duration::days(68) + Duration::hours(12));
    assert_eq!(
        manager.issue_or_renew(false).await.unwrap(),
        RenewalOutcome::DeferredUntilNextRetry
    );

    clock.set(start + Duration::days(69));
    acme.set_next_error(Some(AcmeError::DnsNotPropagated(
        "TXT lookup returned NXDOMAIN".to_string(),
    )));
    let failed_2 = manager.issue_or_renew(false).await.unwrap();
    match failed_2 {
        RenewalOutcome::Failed(reason) => {
            assert_eq!(reason.kind, RenewalFailureKind::DnsNotPropagated);
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    let warning_21 = manager.expiry_warning().unwrap().unwrap();
    assert_eq!(warning_21.days_remaining, 21);
    assert_eq!(warning_21.reason, "DNS not propagated");
    assert!(warning_21.message.contains("21"));
    assert!(warning_21.message.contains("DNS not propagated"));

    let (status, _, body, serial) = https_get(
        https_addr,
        &enrolment.hostname,
        "/api/tls/status",
        acme.ca_der(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serial, initial_meta.serial);
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["days_remaining"], 21);
    assert!(
        payload["renewal_warning"]
            .as_str()
            .unwrap()
            .contains("DNS not propagated")
    );

    clock.set(start + Duration::days(70));
    acme.set_next_error(Some(AcmeError::RateLimited(
        "too many certificates already issued".to_string(),
    )));
    let failed_3 = manager.issue_or_renew(false).await.unwrap();
    match failed_3 {
        RenewalOutcome::Failed(reason) => {
            assert_eq!(reason.kind, RenewalFailureKind::RateLimited);
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    let warning_20 = manager.expiry_warning().unwrap().unwrap();
    assert_eq!(warning_20.days_remaining, 20);
    assert_eq!(warning_20.reason, "rate limited");
    assert!(warning_20.message.contains("20"));
    assert!(warning_20.message.contains("rate limited"));

    let admin_parsed = admin::parse(vec![
        "tls".to_string(),
        "status".to_string(),
        "--tls-dir".to_string(),
        storage.dir().display().to_string(),
    ])
    .unwrap();
    assert_eq!(
        admin_parsed,
        Command::TlsStatus {
            tls_dir: storage.dir().to_path_buf(),
        }
    );
    let cli_output = admin::run_tls_status(storage.dir(), clock.now_utc()).unwrap();
    assert!(cli_output.contains(&enrolment.hostname));
    assert!(cli_output.contains("days_remaining: 20"));
    assert!(cli_output.contains("rate limited"));

    let _ = stop_tx.send(());
    let _ = server_task.await;
}

#[tokio::test]
async fn lan_redirect_loopback_exemption_rebind_detection_and_offline_fallback() {
    let temp = crate::common::unique_temp_dir("lan_tls_redirect_rebind");
    let storage = TlsStorage::new(temp.join("office.tls"));
    let dns = FakePrakariDns::new(TEST_DOMAIN);
    dns.provision_code("rebind-code");
    let clock = TlsClock::fixed(utc(2026, 11, 25, 12, 0, 0));
    let acme = FakeAcme::new(dns.clone(), clock.clone(), 90);
    let manager = CertificateManager::new(
        storage.clone(),
        dns.clone(),
        acme.clone(),
        None,
        clock.clone(),
    );
    let lan_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 50, 250));
    let enrolment = manager
        .enrol("rebind-code", lan_ip, TEST_ACCOUNT_KEY)
        .await
        .unwrap();
    manager.issue_or_renew(true).await.unwrap();

    let runtime = TlsRuntime::load(storage.clone(), 443, clock.clone(), true).unwrap();
    let store = startup::every_day_demo_store().unwrap();
    let base_app = router(
        AppState::new(store, Mode::Demo).with_tls(runtime.clone()),
        None,
    );
    let plain_http = wrap_plain_http(
        base_app,
        LanRedirectConfig {
            hostname: enrolment.hostname.clone(),
            https_port: 443,
            self_check_ok: runtime.self_check_flag(),
            peer_override: None,
        },
    );

    let send_from = |app: &Router, peer: IpAddr, uri: &str| {
        let mut req = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(peer, 54321)));
        app.clone().oneshot(req)
    };

    let lan_peer = IpAddr::V4(Ipv4Addr::new(192, 168, 50, 12));
    let redirected = send_from(&plain_http, lan_peer, "/api/mode").await.unwrap();
    assert_eq!(redirected.status(), StatusCode::FOUND);
    assert_eq!(
        redirected
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        format!("https://{}/api/mode", enrolment.hostname)
    );
    assert!(
        redirected
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .is_none()
    );

    let mut options_req = Request::builder()
        .method(Method::OPTIONS)
        .uri("*")
        .body(Body::empty())
        .unwrap();
    options_req
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(lan_peer, 54321)));
    let options_redirected = plain_http.clone().oneshot(options_req).await.unwrap();
    assert_eq!(options_redirected.status(), StatusCode::FOUND);
    assert_eq!(
        options_redirected
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        format!("https://{}/", enrolment.hostname)
    );

    let loopback_reply = send_from(&plain_http, IpAddr::V4(Ipv4Addr::LOCALHOST), "/api/mode")
        .await
        .unwrap();
    assert_eq!(loopback_reply.status(), StatusCode::OK);
    assert!(loopback_reply.headers().get(FALLBACK_HEADER_NAME).is_none());
    assert!(
        loopback_reply
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .is_none()
    );

    let lookup = FakeLookup::new(Ok(Vec::new()), Ok(vec![lan_ip]));
    let rebind = check_dns_rebind(&enrolment.hostname, &enrolment.domain, lan_ip, &lookup).await;
    let remediation = match rebind {
        RebindCheck::RebindBlocked {
            hostname,
            domain,
            remediation,
        } => {
            assert_eq!(hostname, enrolment.hostname);
            assert_eq!(domain, TEST_DOMAIN);
            assert!(
                remediation
                    .dnsmasq
                    .contains(&format!("rebind-domain-ok=/{TEST_DOMAIN}/"))
            );
            assert!(remediation.fritzbox.contains("Fritz!Box"));
            assert!(remediation.fritzbox.contains("DNS-Rebind-Schutz"));
            assert!(remediation.pfsense_opnsense.contains("pfSense/OPNsense"));
            assert!(remediation.dhcp_alternative.contains("DHCP"));
            remediation
        }
        other => panic!("expected RebindBlocked, got {other:?}"),
    };

    let cli_rebind = admin::run_tls_check_rebind(storage.dir(), None, &lookup)
        .await
        .unwrap();
    assert!(cli_rebind.contains("rebind-domain-ok="));
    assert!(cli_rebind.contains("Fritz!Box"));
    assert!(cli_rebind.contains("pfSense/OPNsense"));

    assert!(
        !self_check_local(
            &enrolment.hostname,
            lan_ip,
            &lookup,
            &runtime.self_check_flag()
        )
        .await
    );
    runtime.set_rebind_remediation(Some(remediation));

    let fallback = send_from(&plain_http, lan_peer, "/api/tls/status")
        .await
        .unwrap();
    assert_eq!(fallback.status(), StatusCode::OK);
    assert_eq!(
        fallback
            .headers()
            .get(FALLBACK_HEADER_NAME)
            .unwrap()
            .to_str()
            .unwrap(),
        FALLBACK_HEADER_VALUE
    );
    assert!(
        fallback
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .is_none()
    );
    let body_bytes = to_bytes(fallback.into_body(), usize::MAX).await.unwrap();
    let status_json: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(status_json["enabled"], true);
    assert_eq!(status_json["self_check_ok"], false);
    assert_eq!(status_json["fallback_banner"], FALLBACK_BANNER);
    assert!(
        status_json["rebind_remediation"]["dnsmasq"]
            .as_str()
            .unwrap()
            .contains(&format!("rebind-domain-ok=/{TEST_DOMAIN}/"))
    );

    lookup.set_system(Ok(vec![lan_ip]));
    assert!(
        self_check_local(
            &enrolment.hostname,
            lan_ip,
            &lookup,
            &runtime.self_check_flag()
        )
        .await
    );
    let resumed_redirect = send_from(&plain_http, lan_peer, "/api/mode").await.unwrap();
    assert_eq!(resumed_redirect.status(), StatusCode::FOUND);
}

#[tokio::test]
async fn tls_status_when_disabled_and_idempotency_helper_stays_for_plain_http_fallback() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let reply = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/tls/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    let body = to_bytes(reply.into_body(), usize::MAX).await.unwrap();
    let parsed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        parsed,
        json!({
            "enabled": false,
            "hostname": null,
            "self_check_ok": false,
            "fallback_banner": null,
            "expires_at": null,
            "days_remaining": null,
            "renewal_warning": null,
            "rebind_remediation": null,
        })
    );
    let bad_query = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/tls/status?x=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_query.status(), StatusCode::BAD_REQUEST);

    let idempotency_source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/lib/idempotency.ts"),
    )
    .unwrap();
    assert!(idempotency_source.contains("export function newIdempotencyKey"));
    assert!(idempotency_source.contains("crypto.getRandomValues"));
    assert!(!idempotency_source.contains("randomUUID"));
}

#[tokio::test]
async fn https_listener_times_out_stalled_tls_handshake_and_http1_headers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let temp = crate::common::unique_temp_dir("lan_tls_timeouts");
    let storage = TlsStorage::new(temp.join("office.tls"));
    let dns = FakePrakariDns::new(TEST_DOMAIN);
    dns.provision_code("timeout-code");
    let clock = TlsClock::fixed(utc(2026, 11, 25, 12, 0, 0));
    let acme = FakeAcme::new(dns.clone(), clock.clone(), 90);
    let manager = CertificateManager::new(
        storage.clone(),
        dns.clone(),
        acme.clone(),
        None,
        clock.clone(),
    );
    let enrolment = manager
        .enrol(
            "timeout-code",
            IpAddr::V4(Ipv4Addr::new(192, 168, 50, 250)),
            TEST_ACCOUNT_KEY,
        )
        .await
        .unwrap();
    manager.issue_or_renew(true).await.unwrap();

    let resolver = Arc::new(LiveCertResolver::from_storage(&storage).unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let https_addr = listener.local_addr().unwrap();
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let timeout = std::time::Duration::from_millis(120);
    let server_task = tokio::spawn(async move {
        serve_https_with_timeouts(
            listener,
            resolver,
            app,
            async {
                let _ = stop_rx.await;
            },
            timeout,
            timeout,
        )
        .await
        .unwrap();
    });

    let mut stalled_tcp = TcpStream::connect(https_addr).await.unwrap();
    let mut buf = [0u8; 16];
    let handshake_closed = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        stalled_tcp.read(&mut buf),
    )
    .await
    .expect("stalled TLS handshake should time out promptly");
    assert!(matches!(handshake_closed, Ok(0) | Err(_)));

    let mut roots = RootCertStore::empty();
    roots.add(acme.ca_der()).unwrap();
    let mut client_config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    client_config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(client_config));

    let raw_partial = TcpStream::connect(https_addr).await.unwrap();
    let server_name = ServerName::try_from(enrolment.hostname.clone()).unwrap();
    let mut stalled_h1 = connector.connect(server_name, raw_partial).await.unwrap();
    stalled_h1
        .write_all(b"GET /api/mode HTTP/1.1\r\nHost: localhost\r\n")
        .await
        .unwrap();
    let h1_closed =
        tokio::time::timeout(std::time::Duration::from_secs(2), stalled_h1.read(&mut buf))
            .await
            .expect("stalled HTTP/1.1 header read should time out promptly");
    assert!(matches!(h1_closed, Ok(0) | Err(_)));

    let raw_ok = TcpStream::connect(https_addr).await.unwrap();
    let server_name = ServerName::try_from(enrolment.hostname.clone()).unwrap();
    let mut ok_h1 = connector.connect(server_name, raw_ok).await.unwrap();
    ok_h1
        .write_all(b"GET /api/mode HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    ok_h1.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));

    let _ = stop_tx.send(());
    let _ = server_task.await;
}
