//! The core's HTTP server: `GET /api/hub` and `POST /api/hub/stop`, on 127.0.0.1 only.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hub_platform::Platform;
use serde::Serialize;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::{API, guard, log, update, version};

pub struct ServeOptions {
    /// 0 lets the OS choose; `RunningServer::port` is the actual port.
    pub port: u16,
    pub data_dir: PathBuf,
    /// Serve `POST /api/hub/stop`; without it that path is a 404.
    pub allow_stop: bool,
    /// Check npm for a newer version on a schedule (the npm build's `run`).
    pub update_check: bool,
}

#[derive(Debug)]
pub enum ServeError {
    AddrInUse,
    Other(io::Error),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::AddrInUse => f.write_str("the port is already in use"),
            ServeError::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ServeError {}

pub struct RunningServer {
    pub port: u16,
    /// Cancelling starts a graceful shutdown; `task` ends when the server has stopped.
    pub shutdown: CancellationToken,
    pub task: tokio::task::JoinHandle<()>,
}

pub const STOP_HEADER: &str = "x-alweice-hub-stop";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HubBody<'a> {
    name: &'a str,
    version: &'a str,
    api: u32,
    pid: u32,
    data_dir: String,
    exec_path: String,
}

struct AppState {
    hub_body: String,
    allow_stop: bool,
    shutdown: CancellationToken,
    hostname: String,
    #[cfg(feature = "test-hooks")]
    hang_file: Option<PathBuf>,
}

fn json(status: StatusCode, body: impl Into<Body>) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        body.into(),
    )
        .into_response()
}

fn forbidden() -> Response {
    json(StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#)
}

fn not_found() -> Response {
    json(StatusCode::NOT_FOUND, r#"{"error":"not found"}"#)
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    // A header that is not valid text cannot be a known host or origin; "\u{0}" fails the checks.
    headers.get(name).map(|v| v.to_str().unwrap_or("\u{0}"))
}

async fn handle(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    #[cfg(feature = "test-hooks")]
    if state.hang_file.as_ref().is_some_and(|f| f.exists()) {
        std::future::pending::<()>().await;
    }

    let method = request.method().as_str();
    let headers = request.headers();
    let host = header_str(headers, header::HOST);
    let origin = header_str(headers, header::ORIGIN);
    if !guard::allowed(method, host, origin, &state.hostname) {
        return forbidden();
    }

    match (method, request.uri().path()) {
        ("GET", "/api/hub") => json(StatusCode::OK, state.hub_body.clone()),
        ("POST", "/api/hub/stop") if state.allow_stop => {
            // A web page cannot send this header without a CORS preflight, which the core never
            // approves.
            let has_header = headers
                .get(STOP_HEADER)
                .is_some_and(|v| v.as_bytes() == b"1");
            if !remote.ip().is_loopback() || !has_header {
                return forbidden();
            }
            state.shutdown.cancel();
            StatusCode::ACCEPTED.into_response()
        }
        _ => not_found(),
    }
}

fn hostname() -> String {
    gethostname::gethostname().to_string_lossy().to_lowercase()
}

/// `update::run_schedule` with the real clock and `check_npm`, until `shutdown`.
fn start_update_schedule(data_dir: PathBuf, shutdown: CancellationToken, platform: &Platform) {
    let Some(http) = update::http_client() else {
        log::append(
            platform,
            "update check",
            "cannot set up HTTPS; not checking",
        );
        return;
    };
    tokio::spawn(async move {
        let schedule = update::run_schedule(&update::SystemClock, &data_dir, || {
            update::check_npm(&data_dir, &http)
        });
        tokio::select! {
            () = shutdown.cancelled() => {}
            () = schedule => {}
        }
    });
}

/// Binds 127.0.0.1:<port> and serves in a task. Returns only after the port is bound.
pub async fn serve(
    opts: ServeOptions,
    platform: Arc<Platform>,
) -> Result<RunningServer, ServeError> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], opts.port)))
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse => ServeError::AddrInUse,
            _ => ServeError::Other(e),
        })?;
    let port = listener.local_addr().map_err(ServeError::Other)?.port();

    let exec_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let hub_body = serde_json::to_string(&HubBody {
        name: "alweice-hub",
        version: version(),
        api: API,
        pid: std::process::id(),
        data_dir: opts.data_dir.to_string_lossy().into_owned(),
        exec_path,
    })
    .map_err(|e| ServeError::Other(io::Error::other(e)))?;

    let shutdown = CancellationToken::new();
    let state = Arc::new(AppState {
        hub_body,
        allow_stop: opts.allow_stop,
        shutdown: shutdown.clone(),
        hostname: hostname(),
        #[cfg(feature = "test-hooks")]
        hang_file: crate::hooks::hang_file(),
    });
    let app = Router::new().fallback(handle).with_state(state);

    log::append(
        &platform,
        "core",
        &format!("listening on http://127.0.0.1:{port}"),
    );
    if opts.update_check {
        start_update_schedule(opts.data_dir.clone(), shutdown.clone(), &platform);
    }
    let signal = shutdown.clone().cancelled_owned();
    let task = tokio::spawn(async move {
        #[cfg(feature = "test-hooks")]
        if let Some(file) = crate::hooks::panic_file().filter(|f| f.exists()) {
            let _ = std::fs::remove_file(&file);
            log::append(&platform, "core", "test hook: the server task panics");
            panic!("HUB_TEST_PANIC_FILE");
        }
        let served = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(signal)
        .await;
        if let Err(e) = served {
            log::append(&platform, "core", &format!("server error: {e}"));
        }
    });
    Ok(RunningServer {
        port,
        shutdown,
        task,
    })
}
