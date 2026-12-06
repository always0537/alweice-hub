//! Everything that differs between operating systems, behind traits.
//! `hub-core` and `hub-cli` only talk to the OS through [`Platform`].

use std::future::Future;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, SystemTime};

mod common;
#[cfg(any(test, feature = "fake"))]
mod fake;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "linux"))]
mod procs;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
use windows as os;
#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("hub-platform supports Windows and Linux");

#[cfg(any(test, feature = "fake"))]
pub use fake::{FakeState, TERMINATE_SELF_PANIC};
#[cfg(target_os = "linux")]
pub use linux::SystemdAutostart;
#[cfg(windows)]
pub use windows::WindowsAutostart;

pub const DEFAULT_PORT: u16 = 7800;

/// What `status` prints when `Linger::lingering()` is `Some(false)`. It names a systemd tool, so
/// it lives here rather than in `hub-cli`.
pub const LINGER_HINT: &str = "Stops when you log out. To keep it running: loginctl enable-linger";

#[derive(Debug)]
pub enum PlatformError {
    Unsupported,
    Io(std::io::Error),
    Failed(String),
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlatformError::Unsupported => f.write_str("not supported on this system"),
            PlatformError::Io(e) => write!(f, "{e}"),
            PlatformError::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for PlatformError {}

impl From<std::io::Error> for PlatformError {
    fn from(e: std::io::Error) -> Self {
        PlatformError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, PlatformError>;

/// Which autostart entry. Each platform decides the actual name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartItem {
    Npm,
    Desktop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutostartState {
    NotRegistered,
    /// `argv` is the entry's full command line, unchanged; `port` comes from a trailing `--port <n>`.
    Registered {
        argv: Vec<String>,
        port: u16,
    },
    Unavailable,
}

pub trait Autostart: Send + Sync {
    fn query(&self, item: AutostartItem) -> Result<AutostartState>;
    /// Overwrites an existing entry.
    fn register(&self, item: AutostartItem, argv: &[String]) -> Result<()>;
    /// `Ok` when there is no entry.
    fn unregister(&self, item: AutostartItem) -> Result<()>;
    /// Windows `"logon"`, Linux `"systemd"`, fake `"fake"`.
    fn mechanism(&self) -> &'static str;
}

pub trait Paths: Send + Sync {
    fn home(&self) -> Result<PathBuf>;
    fn cli_exe_name(&self) -> &'static str;
    fn background_exe_name(&self) -> &'static str;
}

pub trait Processes: Send + Sync {
    fn is_alive(&self, pid: u32) -> bool;
    /// Creation time recorded by the OS; `None` when the process is gone or unreadable.
    fn start_time(&self, pid: u32) -> Option<SystemTime>;
    fn exe_path(&self, pid: u32) -> Option<PathBuf>;
    /// Every readable process of the current user.
    fn exe_paths(&self) -> Vec<PathBuf>;
    /// `Ok` when the process is already gone.
    fn kill_force(&self, pid: u32) -> Result<()>;
    fn spawn_detached(&self, exe: &Path, args: &[String]) -> Result<u32>;
    /// Ends this process at once with exit code 1, without running exit handlers or destructors.
    fn terminate_self(&self) -> !;
}

pub trait Signals: Send + Sync {
    fn wait_for_stop_signal(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

pub trait PathEnv: Send + Sync {
    fn find_other_cli(&self, exclude_dirs: &[PathBuf]) -> Result<Option<PathBuf>>;
    /// Appends `dir` to the user's own PATH unless an equal entry (case-insensitive, ignoring a
    /// trailing separator) is there. Other entries and the value's type stay as they are.
    fn add_user_path(&self, dir: &Path) -> Result<()>;
    /// Removes the entries of the user's own PATH equal to `dir`; `Ok` when there is none.
    fn remove_user_path(&self, dir: &Path) -> Result<()>;
}

pub trait Session: Send + Sync {
    fn has_interactive_desktop(&self) -> bool;
}

pub trait Linger: Send + Sync {
    fn lingering(&self) -> Option<bool>;
}

pub trait Net: Send + Sync {
    /// Connects to 127.0.0.1:<port>. Nobody listening → `ConnectionRefused`; timeout → `TimedOut`.
    fn connect_loopback(&self, port: u16, timeout: Duration) -> std::io::Result<TcpStream>;
}

/// The colour of the taskbar the tray icon sits on.
#[cfg(feature = "desktop")]
pub trait TrayTheme: Send + Sync {
    /// `false` (dark) when the setting cannot be read.
    fn is_light_taskbar(&self) -> bool;
}

pub struct Platform {
    pub autostart: Box<dyn Autostart>,
    pub paths: Box<dyn Paths>,
    pub processes: Box<dyn Processes>,
    pub signals: Box<dyn Signals>,
    pub path_env: Box<dyn PathEnv>,
    pub session: Box<dyn Session>,
    pub linger: Box<dyn Linger>,
    pub net: Box<dyn Net>,
    #[cfg(feature = "desktop")]
    pub tray_theme: Box<dyn TrayTheme>,
    /// HUB_DATA_DIR (lets tests move the data directory); `native()` reads it once, the fake takes it from `FakeState`.
    pub data_dir_override: Option<PathBuf>,
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Platform {
    /// The implementation for the OS this was compiled for. Reads HUB_DATA_DIR and HUB_SERVICE_NAME once.
    pub fn native() -> Platform {
        let data_dir_override = non_empty_env("HUB_DATA_DIR").map(PathBuf::from);
        let service_name = non_empty_env("HUB_SERVICE_NAME");
        os::native(service_name, data_dir_override)
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn fake(state: FakeState) -> Platform {
        fake::platform(state)
    }
}
