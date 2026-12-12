use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use api::app::{AppState, Mode, router};
use api::cli::{self, Config, Source};
use api::managed_backup::bucket::LocalDirectoryBucket;
use api::managed_backup::keys::{ManagedBackupKeys, default_rustic_meta_dir};
use api::session::Sessions;
use api::snapshots::ManagedBackupWorker;
use api::test_clock::{self, TestClock};
use api::test_peer::{self, PeerOverride};
use api::tls::listener::{HTTP1_HEADER_READ_TIMEOUT, serve_https};
use api::tls::rebind::{
    RebindCheck, SELF_CHECK_INTERVAL_SECS, SystemAndDohLookup, check_dns_rebind, self_check_local,
};
use api::tls::redirect::{LanRedirectConfig, wrap_plain_http};
use api::tls::storage::{TlsStorage, default_tls_dir};
use api::tls::{TlsClock, TlsRuntime};
use api::{admin_channel, snapshots, startup};
use axum::body::Body;
use axum::extract::ConnectInfo;
use hyper::Request;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use prakari::backup::Scheduler;
use prakari::db::Clock;
use prakari::migrations;
use tokio::sync::watch;
use tower::Service;

const UI_DIRECTORY: &str = "ui/dist";

#[tokio::main]
async fn main() -> ExitCode {
    let config = match cli::parse(std::env::args().skip(1)) {
        Ok(config) => config,
        Err(failure) => {
            eprintln!("{failure}");
            return ExitCode::from(2);
        }
    };
    match serve(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(config: Config) -> Result<(), String> {
    let stop = StopSignals::install()?;
    let (store, mode, demo_template) = match &config.source {
        Source::Demo | Source::DemoEveryDay => {
            let (store, template) = startup::demo_store_with_template(
                config.share.as_deref(),
                config.source.demo_open_weekdays().unwrap_or_default(),
            )
            .map_err(|failure| failure.to_string())?;
            (store, Mode::Demo, Some(template))
        }
        Source::Database(path) => {
            let store = startup::database_store(
                path,
                Clock::System,
                migrations::STEPS,
                config.share.as_deref(),
            )
            .map_err(|failure| failure.to_string())?;
            (store, Mode::Database, None)
        }
    };
    let cleanup = (mode == Mode::Demo).then(|| store.workers_stopped());
    let served = serve_store(config, store, mode, demo_template, stop).await;
    if let Some(cleanup) = cleanup {
        cleanup.await;
    }
    served
}

fn load_tls_runtime(config: &Config) -> Result<Option<(SocketAddr, TlsRuntime)>, String> {
    let Some(tls_bind) = config.tls_bind else {
        return Ok(None);
    };
    let tls_dir = match (&config.tls_dir, &config.source) {
        (Some(dir), _) => dir.clone(),
        (None, Source::Database(path)) => default_tls_dir(path),
        (None, Source::Demo | Source::DemoEveryDay) => {
            return Err("--tls-bind requires --tls-dir in demo mode".to_string());
        }
    };
    let storage = TlsStorage::new(tls_dir);
    let runtime = TlsRuntime::load(storage, tls_bind.port(), TlsClock::System, false)?;
    Ok(Some((tls_bind, runtime)))
}

fn spawn_tls_self_check(runtime: TlsRuntime, mut stop_rx: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let lookup = SystemAndDohLookup;
        let run_once = async {
            let Ok(Some(enrolment)) = runtime.storage().read_enrolment() else {
                return;
            };
            let Some(expected_ip) = enrolment
                .last_lan_ip
                .as_deref()
                .and_then(|text| text.parse::<IpAddr>().ok())
            else {
                return;
            };
            match check_dns_rebind(&enrolment.hostname, &enrolment.domain, expected_ip, &lookup)
                .await
            {
                RebindCheck::Ok => {
                    runtime.set_self_check_ok(true);
                    runtime.set_rebind_remediation(None);
                }
                RebindCheck::RebindBlocked { remediation, .. } => {
                    runtime.set_self_check_ok(false);
                    runtime.set_rebind_remediation(Some(remediation));
                }
                _ => {
                    runtime.set_self_check_ok(false);
                }
            }
        };
        run_once.await;
        let mut interval = tokio::time::interval(Duration::from_secs(SELF_CHECK_INTERVAL_SECS));
        interval.tick().await;
        loop {
            tokio::select! {
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() {
                        break;
                    }
                }
                _ = interval.tick() => {
                    if let Ok(Some(enrolment)) = runtime.storage().read_enrolment()
                        && let Some(expected_ip) = enrolment
                            .last_lan_ip
                            .as_deref()
                            .and_then(|text| text.parse::<IpAddr>().ok())
                    {
                        let ok = self_check_local(
                            &enrolment.hostname,
                            expected_ip,
                            &lookup,
                            &runtime.self_check_flag(),
                        )
                        .await;
                        if ok {
                            runtime.set_rebind_remediation(None);
                        }
                    }
                }
            }
        }
    });
}

async fn serve_store(
    config: Config,
    store: api::store::Store,
    mode: Mode,
    demo_template: Option<PathBuf>,
    stop: StopSignals,
) -> Result<(), String> {
    let tls_setup = load_tls_runtime(&config)?;
    let test_clock = config.test_clock.then(|| TestClock::new(store.clone()));
    let sessions = match &test_clock {
        Some(clock) => clock.sessions(),
        None => Sessions::default(),
    };
    let reset_store = store.clone();
    let reset_sessions = sessions.clone();
    let managed_worker = match &config.managed_backup {
        Some(settings) => {
            let keys = ManagedBackupKeys::load_from_file(&settings.keys_file)
                .map_err(|failure| failure.to_string())?;
            let bucket = Arc::new(LocalDirectoryBucket::office_write_only(
                settings.bucket_dir.clone(),
            ));
            let rustic_meta_dir = config
                .share
                .as_ref()
                .map(|_| default_rustic_meta_dir(&settings.keys_file));
            Some(ManagedBackupWorker {
                keys,
                bucket,
                share_dir: config.share.clone(),
                rustic_meta_dir,
            })
        }
        None => None,
    };
    if let Source::Database(path) = &config.source {
        admin_channel::start(path, store.clone(), sessions.clone()).await?;
        let schedule = startup::snapshot_schedule(path, &config.snapshots);
        snapshots::spawn_with_managed_backup(
            Scheduler::new(path.clone(), schedule),
            Clock::System,
            managed_worker,
        );
    }
    let ui_directory = Some(PathBuf::from(UI_DIRECTORY)).filter(|path| path.is_dir());
    let peer_override = config.test_clock.then(PeerOverride::default);
    let mut state = AppState::with_sessions(store, mode, sessions)
        .with_office_networks(config.office_networks)
        .with_no_remote_second_factor(config.no_remote_second_factor);
    if config.no_remote_second_factor {
        eprintln!(
            "WARNING: --no-remote-second-factor is enabled; remote sign-ins will not require a second factor"
        );
    }
    if let Some(peer) = &peer_override {
        state = state.with_peer_override(peer.clone());
    }
    if let Some((_, runtime)) = &tls_setup {
        state = state.with_tls(runtime.clone());
    }
    let app = router(state, ui_directory);
    let app = match &test_clock {
        Some(clock) => test_clock::mount(app, clock.clone()),
        None => app,
    };
    let app = match &peer_override {
        Some(peer) => test_peer::mount(app, peer.clone()),
        None => app,
    };
    let app = match (demo_template, test_clock, peer_override.clone()) {
        (Some(template), Some(clock), Some(peer)) => {
            let reset_route = axum::Router::new().route(
                "/api/test/reset",
                axum::routing::post(move || {
                    let store = reset_store.clone();
                    let sessions = reset_sessions.clone();
                    let template = template.clone();
                    let clock = clock.clone();
                    let peer = peer.clone();
                    async move {
                        let restored = store.restore_from_file(template).await;
                        match restored {
                            Ok(Ok(())) => {
                                sessions.clear_all();
                                peer.set(None);
                                match clock.reset().await {
                                    Ok(()) => axum::http::StatusCode::NO_CONTENT,
                                    Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                }
                            }
                            _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        }
                    }
                }),
            );
            app.merge(reset_route)
        }
        _ => app,
    };
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(async move {
        stop.requested().await;
        let _ = stop_tx.send(true);
    });
    let (plain_app, https_task) = match tls_setup {
        Some((tls_bind, runtime)) => {
            let tls_listener = tokio::net::TcpListener::bind(tls_bind)
                .await
                .map_err(|failure| format!("cannot bind {tls_bind}: {failure}"))?;
            eprintln!(
                "prakari-server listening on https://{tls_bind} ({})",
                runtime.hostname()
            );
            spawn_tls_self_check(runtime.clone(), stop_rx.clone());
            let redirect_config = LanRedirectConfig {
                hostname: runtime.hostname().to_string(),
                https_port: runtime.https_port(),
                self_check_ok: runtime.self_check_flag(),
                peer_override: peer_override.clone(),
            };
            let plain_app = wrap_plain_http(app.clone(), redirect_config);
            let mut https_stop = stop_rx.clone();
            let resolver = runtime.resolver();
            let handle = tokio::spawn(async move {
                serve_https(tls_listener, resolver, app, async move {
                    wait_for_stop(&mut https_stop).await;
                })
                .await
            });
            (plain_app, Some(handle))
        }
        None => (app, None),
    };
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .map_err(|failure| format!("cannot bind {}: {failure}", config.bind))?;
    eprintln!("prakari-server listening on {}", config.bind);
    let served = serve_http(listener, plain_app, stop_rx.clone()).await;
    if let Some(handle) = https_task {
        let _ = handle.await;
    }
    if let Source::Database(path) = &config.source {
        admin_channel::remove_token_file(path);
    }
    served
}

async fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>) {
    while !*stop_rx.borrow() {
        if stop_rx.changed().await.is_err() {
            break;
        }
    }
}

fn is_transient_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    )
}

async fn serve_http(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    mut stop_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (close_tx, close_rx) = watch::channel(());
    loop {
        let (tcp_stream, peer_addr) = tokio::select! {
            _ = wait_for_stop(&mut stop_rx) => {
                let _ = shutdown_tx.send(true);
                break;
            }
            accepted = listener.accept() => match accepted {
                Ok(pair) => pair,
                Err(failure) => {
                    if is_transient_accept_error(&failure) {
                        continue;
                    }
                    eprintln!("http accept error: {failure}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            },
        };
        let _ = tcp_stream.set_nodelay(true);
        let app = app.clone();
        let mut conn_stop = shutdown_rx.clone();
        let conn_guard = close_rx.clone();
        tokio::spawn(async move {
            let io = TokioIo::new(tcp_stream);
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
                .header_read_timeout(HTTP1_HEADER_READ_TIMEOUT);
            builder.http2().timer(TokioTimer::new());
            let mut conn = std::pin::pin!(builder.serve_connection_with_upgrades(io, service));
            tokio::select! {
                _ = conn.as_mut() => {}
                _ = wait_for_stop(&mut conn_stop) => {
                    conn.as_mut().graceful_shutdown();
                    let _ = conn.await;
                }
            }
            drop(conn_guard);
        });
    }
    drop(close_rx);
    close_tx.closed().await;
    Ok(())
}

#[cfg(unix)]
struct StopSignals {
    interrupt: tokio::signal::unix::Signal,
    terminate: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl StopSignals {
    fn install() -> Result<Self, String> {
        use tokio::signal::unix::{SignalKind, signal};
        let failed = |failure: std::io::Error| format!("cannot handle signals: {failure}");
        Ok(StopSignals {
            interrupt: signal(SignalKind::interrupt()).map_err(failed)?,
            terminate: signal(SignalKind::terminate()).map_err(failed)?,
        })
    }

    async fn requested(mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
        }
    }
}

#[cfg(not(unix))]
struct StopSignals;

#[cfg(not(unix))]
impl StopSignals {
    fn install() -> Result<Self, String> {
        Ok(StopSignals)
    }

    async fn requested(self) {
        let _ = tokio::signal::ctrl_c().await;
    }
}
