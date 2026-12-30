//! `alweice-hub serve`: the start-up steps, in an order the messages depend on, and the stop.
//!
//! The steps: create the data folder; read `config.json`; lock `core.lock`; open and upgrade
//! `hub.db`; write a new `token`; listen on 127.0.0.1:<port>; write `core.json`. The caller then
//! prints the address. The core stops on the platform's stop signal (Ctrl+C) or on
//! `POST /api/hub/stop`, the same way.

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
    /// `serve --port` or `HUB_PORT`; `None` takes the port from `config.json`. 0 picks a free
    /// port.
    pub port: Option<u16>,
    pub web_dir: PathBuf,
    /// Where agents' folders are looked for (`HUB_TEST_HOME` replaces it in tests); `None` when
    /// the home folder cannot be found.
    pub home: Option<PathBuf>,
    pub search_path: Option<OsString>,
    pub hooks: TestHooks,
    /// How the core updates its own install (`POST /api/hub/update`).
    pub updater: Arc<dyn Updater>,
    pub pty: Arc<dyn PtyHost>,
}

#[derive(Debug)]
pub enum StartError {
    DataDir(PathBuf, io::Error),
    /// Another core holds the lock; the pid from its `core.json` when readable.
    Locked(Option<u32>),
    Lock(io::Error),
    Store(StoreError),
    Token(io::Error),
    PortInUse(u16),
    Listen(u16, io::Error),
    CoreFile(io::Error),
    Config(ConfigError),
}

/// The exit code `serve` ends with when another try would fail the same way (systemd's
/// `RestartPreventExitStatus=3` does not restart it then).
pub const EXIT_DO_NOT_RESTART: u8 = 3;

impl StartError {
    /// 3 for "another core holds the lock", "the port is in use", "config.json is not valid"
    /// and "the database is newer than this program"; 1 for everything else.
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

/// Appends `Start failed: <error>` to `logs/core.log`: a core started in the background has no
/// terminal to show it in.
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

/// The content of `core.json`: `{"pid":1234,"port":7800,"startedAt":1765090000123,
/// "hubId":"01JF3Q8V7N2M4K5P6R7S8T9V0W","boundToSession":false}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreFile {
    pub pid: u32,
    pub port: u16,
    /// When the core's process was created (ms since 1970, from the OS), so `stop` can tell it
    /// from another process that got the same pid later. `None` in a `core.json` written
    /// before this field existed.
    #[serde(rename = "startedAt", default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    /// This install's id from `hub_meta`, so `status` can report it without opening `hub.db`.
    /// `None` when it could not be read, and in a `core.json` written before it was recorded.
    #[serde(rename = "hubId", default, skip_serializing_if = "Option::is_none")]
    pub hub_id: Option<String>,
    /// Whether the core ends when the session that started it ends ([`Platform::bound_to_session`],
    /// asked once at start). False in a `core.json` written before it was recorded.
    #[serde(rename = "boundToSession", default)]
    pub bound_to_session: bool,
}

pub fn read_core_file(data_dir: &Path) -> Option<CoreFile> {
    let bytes = fs::read(data_dir.join(CORE_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes a temporary file and renames it over `core.json`, so a reader never sees half of it.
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
    /// The settings read at start.
    config: config::Config,
    /// Held until the core stops.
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

    /// Whether the `update-check` setting was on when the core started.
    pub fn update_check(&self) -> bool {
        self.config.update_check
    }

    pub fn web_found(&self) -> bool {
        self.server.web_found()
    }

    pub fn web_dir(&self) -> &Path {
        &self.web_dir
    }

    /// Serves until `shutdown` completes or `POST /api/hub/stop` asks to stop, then removes
    /// `core.json` and stops, ending the live sessions and the terminals at the same time. Returns
    /// `shutdown`'s error when it could not wait for the signal.
    pub async fn run_until(self, shutdown: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        let stop_requested = self.server.stop_requested();
        let result = tokio::select! {
            r = shutdown => r,
            () = stop_requested => {
                self.log.info("Stop requested through the API.");
                Ok(())
            }
        };
        if let Err(e) = &result {
            self.log
                .error(&format!("Cannot wait for the stop signal: {e}"));
        }
        // First, so it is gone even if Windows ends the process while open requests finish
        // (closing the console window leaves only a few seconds).
        if read_core_file(&self.data_dir).is_some_and(|c| c.pid == std::process::id()) {
            let _ = fs::remove_file(self.data_dir.join(CORE_FILE));
        }
        // The live sessions and the terminals end while the open requests finish, not after (K24):
        // all are over within 4 seconds, under the 5 that systemd and Windows allow.
        let sessions = self.server.sessions();
        let terminals = self.server.terminals();
        let (stopped, (), ()) = tokio::join!(
            self.server.stop(),
            sessions.shutdown(),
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

    // Read even when the port was given: a core never runs with a config.json it cannot read.
    let config = config::load(&dir).map_err(StartError::Config)?;
    let wanted_port = opts.port.unwrap_or(config.port);

    // The lock file is only locked, never read: on Windows a locked range cannot be read by
    // another process, so the pid lives in core.json.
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
    // Not worth refusing to start over: `status` then reports no id.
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
    // Asked from the OS, not taken from the clock: `stop` compares it with what the OS says
    // about the pid later.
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
            // Only used when ssh asks for a password (adding a machine); an empty path then
            // fails that one step.
            askpass_exe: std::env::current_exe().unwrap_or_default(),
            updater: opts.updater,
            pty: opts.pty,
            computer_name,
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
