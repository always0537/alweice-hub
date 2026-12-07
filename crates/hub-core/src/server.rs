//! The HTTP server: the request checks in order (Host → method → Origin → Content-Type → body
//! limit → routes), the routes, and the response headers every answer carries.

use std::ffi::OsString;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rusqlite::Connection;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::API_VERSION;
use crate::clock::Clock;
use crate::error::ApiError;
use crate::guard;
use crate::log::Log;
use crate::web::WebFiles;

/// The largest request body accepted.
pub const BODY_LIMIT: usize = 64 * 1024;

pub const CSP: &str = "default-src 'self'; frame-ancestors 'none'";

/// How long a stop waits for open requests before dropping them.
const STOP_GRACE: Duration = Duration::from_secs(5);

pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    /// This run's CLI token (the content of the `token` file).
    pub token: String,
    pub clock: Arc<dyn Clock>,
    /// Replaces PATH when looking for agent CLIs (`HUB_TEST_PATH` with the `test-hooks`
    /// feature); `None` uses the real PATH.
    pub search_path: Option<OsString>,
}

/// The database connection, used from blocking tasks.
#[derive(Clone)]
pub(crate) struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub(crate) async fn call<T, F>(&self, f: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = db.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut conn).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

pub struct AppState {
    pub(crate) port: u16,
    pub(crate) config: ServerConfig,
    pub(crate) db: Db,
    pub(crate) web: WebFiles,
    pub(crate) log: Log,
}

impl AppState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        self.log.error(&format!("{context}: {err}"));
        ApiError::internal()
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }
}

async fn auth_state(State(state): State<Arc<AppState>>) -> Response {
    let password_set = state
        .db
        .call(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM auth)", [], |r| r.get(0)))
        .await;
    match password_set {
        Ok(password_set) => {
            let password_set: bool = password_set;
            axum::Json(json!({
                "api": API_VERSION,
                "passwordSet": password_set,
                "signedIn": false,
            }))
            .into_response()
        }
        Err(e) => state.internal("auth/state", e).into_response(),
    }
}

async fn fallback(State(state): State<Arc<AppState>>, method: Method, uri: Uri) -> Response {
    if guard::is_api_path(uri.path()) {
        return ApiError::not_found().into_response();
    }
    state.web.respond(&method, uri.path()).await
}

async fn method_not_allowed() -> ApiError {
    ApiError::method_not_allowed()
}

/// `RequestBodyLimitLayer` and the body extractors answer 413 in plain text; give it the API's
/// error body.
async fn json_413(resp: Response) -> Response {
    let is_json = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if resp.status() == StatusCode::PAYLOAD_TOO_LARGE && !is_json {
        return ApiError::payload_too_large().into_response();
    }
    resp
}

pub(crate) fn router(state: Arc<AppState>) -> Router {
    // The last layer added runs first.
    Router::new()
        .route("/api/auth/state", get(auth_state))
        .fallback(fallback)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(RequestBodyLimitLayer::new(BODY_LIMIT))
        .layer(from_fn_with_state(state.clone(), guard::middleware))
        .layer(map_response(json_413))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        ))
        .with_state(state)
}

pub struct RunningServer {
    addr: SocketAddr,
    web_found: bool,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<io::Result<()>>,
}

impl RunningServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn web_found(&self) -> bool {
        self.web_found
    }

    /// Stops accepting, lets open requests finish (up to a few seconds) and returns.
    pub async fn stop(mut self) -> io::Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        match tokio::time::timeout(STOP_GRACE, &mut self.task).await {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => Err(io::Error::other(e)),
            Err(_) => {
                self.task.abort();
                Ok(())
            }
        }
    }
}

/// Serves on `listener` in a background task. `conn` is the opened, upgraded `hub.db`.
pub async fn serve(
    listener: TcpListener,
    conn: Connection,
    config: ServerConfig,
) -> io::Result<RunningServer> {
    let addr = listener.local_addr()?;
    let web = WebFiles::new(&config.web_dir);
    let web_found = web.found();
    let state = Arc::new(AppState {
        port: addr.port(),
        log: Log::new(&config.data_dir),
        db: Db(Arc::new(Mutex::new(conn))),
        web,
        config,
    });
    let app = router(state);
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    Ok(RunningServer {
        addr,
        web_found,
        stop: Some(stop),
        task,
    })
}
