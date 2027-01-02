use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, TryLockError};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
use base64::Engine;
#[cfg(test)]
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
pub use hub_base::random_secret;
use hub_platform::Platform;
use hub_platform::pty::PtyHost;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

use crate::clock::Clock;
use crate::config::{self, ConfigError};
use crate::log::Log;
use crate::self_update::Updater;
use crate::server::{self, RunningServer, ServerConfig, TestHooks};
use crate::store::{self, StoreError};

pub const LOCK_FILE: &str = "core.lock";
pub const CORE_FILE: &str = "core.json";
pub const TOKEN_FILE: &str = "token";

pub struct ServeOptions {
    pub data_dir: PathBuf,
    pub port: Option<u16>,
    pub web_dir: PathBuf,
    pub home: Option<PathBuf>,
    pub search_path: Option<OsString>,
    pub hooks: TestHooks,
    pub updater: Arc<dyn Updater>,
    pub pty: Arc<dyn PtyHost>,
    pub licenses: &'static str,
}

#[derive(Debug)]
pub enum StartError {
    DataDir(PathBuf, io::Error),
    Locked(Option<u32>),
    Lock(io::Error),
    Store(StoreError),
    Token(io::Error),
    PortInUse(u16),
    Listen(u16, io::Error),
    CoreFile(io::Error),
    Config(ConfigError),
}

/// systemd does not restart the core after this code (`RestartPreventExitStatus=3`).
pub const EXIT_DO_NOT_RESTART: u8 = 3;

impl StartError {
    pub fn exit_code(&self) -> u8 {
        match self {
            StartError::Locked(_)
            | StartError::PortInUse(_)
            | StartError::Config(ConfigError::Invalid(_))
            | StartError::Store(StoreError::Newer) => EXIT_DO_NOT_RESTART,
            _ => 1,
        }
    }
}

pub fn log_start_failure(data_dir: &Path, err: &StartError) {
    Log::new(data_dir).error(&format!("Start failed: {err}"));
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::DataDir(dir, e) => {
                write!(f, "Cannot create the data folder {}: {e}", dir.display())
            }
            StartError::Locked(Some(pid)) => write!(
                f,
                "Another core is already running for this data folder (pid {pid})."
            ),
            StartError::Locked(None) => {
                f.write_str("Another core is already running for this data folder.")
            }
            StartError::Lock(e) => write!(f, "Cannot lock {LOCK_FILE}: {e}"),
            StartError::Store(e) => write!(f, "{e}"),
            StartError::Token(e) => write!(f, "Cannot write the token file: {e}"),
            StartError::PortInUse(port) => write!(f, "Port {port} is in use."),
            StartError::Listen(port, e) => write!(f, "Cannot listen on 127.0.0.1:{port}: {e}"),
            StartError::CoreFile(e) => write!(f, "Cannot write {CORE_FILE}: {e}"),
            StartError::Config(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StartError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreFile {
    pub pid: u32,
    pub port: u16,
    /// From the OS, as a pid can be given to another process later. `None` in an older
    /// `core.json`.
    #[serde(rename = "startedAt", default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// `None` in an older `core.json`.
    #[serde(rename = "hubId", default, skip_serializing_if = "Option::is_none")]
    pub hub_id: Option<String>,
    /// False in an older `core.json`.
    #[serde(rename = "boundToSession", default)]
    pub bound_to_session: bool,
}

pub fn read_core_file(data_dir: &Path) -> Option<CoreFile> {
    let bytes = fs::read(data_dir.join(CORE_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_core_file(data_dir: &Path, record: &CoreFile) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    let tmp = data_dir.join(format!("{CORE_FILE}.{}.tmp", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, data_dir.join(CORE_FILE)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub struct Running {
    server: RunningServer,
    data_dir: PathBuf,
    web_dir: PathBuf,
    log: Log,
    config: config::Config,
    _lock: File,
}

impl Running {
    pub fn local_addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    pub fn port(&self) -> u16 {
        self.local_addr().port()
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port())
    }

    pub fn update_check(&self) -> bool {
        self.config.update_check
    }

    pub fn web_found(&self) -> bool {
        self.server.web_found()
    }

    pub fn web_dir(&self) -> &Path {
        &self.web_dir
    }

    pub async fn run_until(self, shutdown: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        let stop_requested = self.server.stop_requested();
        let (result, reason) = tokio::select! {
            r = shutdown => (r, None),
            reason = stop_requested => {
                self.log.info("Stop requested through the API.");
                (Ok(()), reason)
            }
        };
        if let Err(e) = &result {
            self.log
                .error(&format!("Cannot wait for the stop signal: {e}"));
        }
        // First: closing the console window on Windows leaves only a few seconds.
        if read_core_file(&self.data_dir).is_some_and(|c| c.pid == std::process::id()) {
            let _ = fs::remove_file(self.data_dir.join(CORE_FILE));
        }
        // systemd and Windows end the Hub 5 seconds after they ask it to stop.
        let sessions = self.server.sessions();
        let terminals = self.server.terminals();
        let (stopped, (), ()) = tokio::join!(
            self.server.stop(),
            sessions.shutdown(reason),
            terminals.shutdown()
        );
        if let Err(e) = stopped {
            self.log.error(&format!("Server error: {e}"));
        }
        self.log.info("Stopped.");
        result
    }
}

pub async fn start(
    opts: ServeOptions,
    platform: &dyn Platform,
    clock: Arc<dyn Clock>,
) -> Result<Running, StartError> {
    let dir = opts.data_dir;
    platform
        .create_private_dir(&dir)
        .map_err(|e| StartError::DataDir(dir.clone(), e))?;

    let config = config::load(&dir).map_err(StartError::Config)?;
    let wanted_port = opts.port.unwrap_or(config.port);

    // Never read: on Windows another process cannot read a locked range.
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))
        .map_err(StartError::Lock)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(StartError::Locked(read_core_file(&dir).map(|c| c.pid)));
        }
        Err(TryLockError::Error(e)) => return Err(StartError::Lock(e)),
    }

    let conn = store::open(&dir).map_err(StartError::Store)?;
    let hub_id = store::hub_id(&conn)
        .map_err(|e| Log::new(&dir).error(&format!("Cannot read the hub id: {e}")))
        .ok()
        .flatten();

    let token = random_secret();
    platform
        .write_private_file(&dir.join(TOKEN_FILE), token.as_bytes())
        .map_err(StartError::Token)?;

    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], wanted_port)))
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse => StartError::PortInUse(wanted_port),
            _ => StartError::Listen(wanted_port, e),
        })?;
    let port = listener
        .local_addr()
        .map_err(|e| StartError::Listen(wanted_port, e))?
        .port();

    let pid = std::process::id();
    let started_at = platform.process_started_at(pid).ok_or_else(|| {
        StartError::CoreFile(io::Error::other("cannot read this process's creation time"))
    })?;

    let log = Log::new(&dir);
    let computer_name = platform.computer_name().unwrap_or_else(|e| {
        log.error(&format!("Couldn't read this computer's name: {e}"));
        "unknown".to_string()
    });
    let server = server::serve(
        listener,
        conn,
        ServerConfig {
            data_dir: dir.clone(),
            web_dir: opts.web_dir.clone(),
            token,
            clock,
            home: opts.home,
            search_path: opts.search_path,
            hooks: opts.hooks,
            proxy_origins: config.proxy_origins.clone(),
            askpass_exe: std::env::current_exe().unwrap_or_default(),
            updater: opts.updater,
            pty: opts.pty,
            computer_name,
            licenses: opts.licenses,
        },
    )
    .await
    .map_err(|e| StartError::Listen(port, e))?;

    let record = CoreFile {
        pid,
        port,
        started_at: Some(started_at),
        hub_id,
        bound_to_session: platform.bound_to_session(),
    };
    if let Err(e) = write_core_file(&dir, &record) {
        let _ = server.stop().await;
        return Err(StartError::CoreFile(e));
    }
    log.info(&format!("Started: pid {pid}, http://127.0.0.1:{port}/"));
    Ok(Running {
        server,
        data_dir: dir,
        web_dir: opts.web_dir,
        log,
        config,
        _lock: lock,
    })
}

#[cfg(test)]
mod tests;
