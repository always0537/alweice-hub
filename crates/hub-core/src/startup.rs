//! `alweice-hub serve`: the start-up steps, in an order the messages depend on, and the stop.
//!
//! The steps: create the data folder; lock `core.lock`; open and upgrade `hub.db`; write a new
//! `token`; listen on 127.0.0.1:<port>; write `core.json`. The caller then prints the address.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, TryLockError};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_platform::Platform;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

use crate::clock::Clock;
use crate::log::Log;
use crate::server::{self, RunningServer, ServerConfig};
use crate::store::{self, StoreError};

pub const LOCK_FILE: &str = "core.lock";
pub const CORE_FILE: &str = "core.json";
pub const TOKEN_FILE: &str = "token";

pub struct ServeOptions {
    pub data_dir: PathBuf,
    /// 0 picks a free port.
    pub port: u16,
    pub web_dir: PathBuf,
    /// Where agents' folders are looked for (`HUB_TEST_HOME` replaces it in tests); `None` when
    /// the home folder cannot be found.
    pub home: Option<PathBuf>,
    pub search_path: Option<OsString>,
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
        }
    }
}

impl std::error::Error for StartError {}

/// The content of `core.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreFile {
    pub pid: u32,
    pub port: u16,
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

/// 32 random bytes, base64url without padding.
pub fn random_secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub struct Running {
    server: RunningServer,
    data_dir: PathBuf,
    web_dir: PathBuf,
    log: Log,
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

    pub fn web_found(&self) -> bool {
        self.server.web_found()
    }

    pub fn web_dir(&self) -> &Path {
        &self.web_dir
    }

    /// Serves until `shutdown` completes, then stops and removes `core.json`. Returns
    /// `shutdown`'s error when it could not wait for the signal.
    pub async fn run_until(self, shutdown: impl Future<Output = io::Result<()>>) -> io::Result<()> {
        let result = shutdown.await;
        if let Err(e) = &result {
            self.log
                .error(&format!("Cannot wait for the stop signal: {e}"));
        }
        // First, so it is gone even if Windows ends the process while open requests finish
        // (closing the console window leaves only a few seconds).
        if read_core_file(&self.data_dir).is_some_and(|c| c.pid == std::process::id()) {
            let _ = fs::remove_file(self.data_dir.join(CORE_FILE));
        }
        if let Err(e) = self.server.stop().await {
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

    let token = random_secret();
    platform
        .write_private_file(&dir.join(TOKEN_FILE), token.as_bytes())
        .map_err(StartError::Token)?;

    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], opts.port)))
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse => StartError::PortInUse(opts.port),
            _ => StartError::Listen(opts.port, e),
        })?;
    let port = listener
        .local_addr()
        .map_err(|e| StartError::Listen(opts.port, e))?
        .port();

    let log = Log::new(&dir);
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
        },
    )
    .await
    .map_err(|e| StartError::Listen(port, e))?;

    let pid = std::process::id();
    if let Err(e) = write_core_file(&dir, &CoreFile { pid, port }) {
        let _ = server.stop().await;
        return Err(StartError::CoreFile(e));
    }
    log.info(&format!("Started: pid {pid}, http://127.0.0.1:{port}/"));
    Ok(Running {
        server,
        data_dir: dir,
        web_dir: opts.web_dir,
        log,
        _lock: lock,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;
    use hub_platform::FakePlatform;

    fn opts(dir: &Path) -> ServeOptions {
        ServeOptions {
            data_dir: dir.join("data"),
            port: 0,
            web_dir: dir.join("web"),
            home: Some(dir.join("home")),
            search_path: None,
        }
    }

    #[test]
    fn secrets_are_32_random_bytes() {
        let a = random_secret();
        assert_eq!(URL_SAFE_NO_PAD.decode(&a).unwrap().len(), 32);
        assert_ne!(a, random_secret());
    }

    #[test]
    fn core_file_reading() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_core_file(dir.path()), None);
        fs::write(dir.path().join(CORE_FILE), "{not json").unwrap();
        assert_eq!(read_core_file(dir.path()), None);
        write_core_file(dir.path(), &CoreFile { pid: 7, port: 7801 }).unwrap();
        assert_eq!(
            read_core_file(dir.path()),
            Some(CoreFile { pid: 7, port: 7801 })
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(CORE_FILE)).unwrap(),
            r#"{"pid":7,"port":7801}"#
        );
    }

    #[tokio::test]
    async fn start_listens_on_loopback_and_writes_core_json() {
        let dir = tempfile::tempdir().unwrap();
        let platform = FakePlatform::new(dir.path());
        let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .unwrap();
        let data = dir.path().join("data");
        assert_eq!(running.local_addr().ip().to_string(), "127.0.0.1");
        assert_ne!(running.port(), 0);
        assert_eq!(
            running.url(),
            format!("http://127.0.0.1:{}/", running.port())
        );
        assert!(!running.web_found());
        assert_eq!(
            read_core_file(&data),
            Some(CoreFile {
                pid: std::process::id(),
                port: running.port()
            })
        );
        assert_eq!(fs::read_to_string(data.join(TOKEN_FILE)).unwrap().len(), 43);
        assert!(data.join(store::DB_FILE).is_file());

        platform.trigger_shutdown();
        running
            .run_until(platform.wait_for_shutdown())
            .await
            .unwrap();
        assert!(!data.join(CORE_FILE).exists());
        let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
        assert!(log.contains(" INFO Started: pid "), "{log}");
        assert!(log.contains(" INFO Stopped."), "{log}");
    }

    #[tokio::test]
    async fn stop_keeps_core_json_of_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let platform = FakePlatform::new(dir.path());
        let running = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .unwrap();
        let data = dir.path().join("data");
        let other = CoreFile {
            pid: std::process::id() + 1,
            port: 1,
        };
        write_core_file(&data, &other).unwrap();
        running.run_until(async { Ok(()) }).await.unwrap();
        assert_eq!(read_core_file(&data), Some(other));
    }

    #[tokio::test]
    async fn second_start_on_the_same_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let platform = FakePlatform::new(dir.path());
        let first = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .unwrap();
        let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            format!(
                "Another core is already running for this data folder (pid {}).",
                std::process::id()
            )
        );
        first.run_until(async { Ok(()) }).await.unwrap();
    }

    #[test]
    fn locked_without_core_json_omits_the_pid() {
        assert_eq!(
            StartError::Locked(None).to_string(),
            "Another core is already running for this data folder."
        );
    }

    #[tokio::test]
    async fn newer_database_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let conn = store::open(&data).unwrap();
        conn.execute("UPDATE schema_version SET version = 99", [])
            .unwrap();
        drop(conn);
        let platform = FakePlatform::new(dir.path());
        let err = start(opts(dir.path()), &platform, Arc::new(SystemClock))
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            "This data folder was created by a newer version."
        );
        assert!(!data.join(TOKEN_FILE).exists());
    }
}
