//! Windows implementation (not written yet: every call reports `Unsupported`).

use std::future::Future;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use crate::common::connect_std;
use crate::{
    Autostart, AutostartItem, AutostartState, Linger, Net, PathEnv, Paths, Platform, PlatformError,
    Processes, Result, Session, Signals,
};

struct Stub;

impl Autostart for Stub {
    fn query(&self, _item: AutostartItem) -> Result<AutostartState> {
        Err(PlatformError::Unsupported)
    }
    fn register(&self, _item: AutostartItem, _argv: &[String]) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
    fn unregister(&self, _item: AutostartItem) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
    fn mechanism(&self) -> &'static str {
        "logon"
    }
}

impl Paths for Stub {
    fn home(&self) -> Result<PathBuf> {
        Err(PlatformError::Unsupported)
    }
    fn cli_exe_name(&self) -> &'static str {
        "alweice-hub.exe"
    }
    fn background_exe_name(&self) -> &'static str {
        "alweice-hubw.exe"
    }
}

impl Processes for Stub {
    fn is_alive(&self, _pid: u32) -> bool {
        false
    }
    fn start_time(&self, _pid: u32) -> Option<SystemTime> {
        None
    }
    fn exe_path(&self, _pid: u32) -> Option<PathBuf> {
        None
    }
    fn exe_paths(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn kill_force(&self, _pid: u32) -> Result<()> {
        Err(PlatformError::Unsupported)
    }
    fn spawn_detached(&self, _exe: &Path, _args: &[String]) -> Result<u32> {
        Err(PlatformError::Unsupported)
    }
}

impl Signals for Stub {
    fn wait_for_stop_signal(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(std::future::pending())
    }
}

impl PathEnv for Stub {
    fn find_other_cli(&self, _exclude_dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
        Err(PlatformError::Unsupported)
    }
}

impl Session for Stub {
    fn has_interactive_desktop(&self) -> bool {
        false
    }
}

impl Linger for Stub {
    fn lingering(&self) -> Option<bool> {
        None
    }
}

impl Net for Stub {
    fn connect_loopback(&self, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
        connect_std(port, timeout)
    }
}

pub(crate) fn native(
    _service_name: Option<String>,
    data_dir_override: Option<PathBuf>,
) -> Platform {
    Platform {
        autostart: Box::new(Stub),
        paths: Box::new(Stub),
        processes: Box::new(Stub),
        signals: Box::new(Stub),
        path_env: Box::new(Stub),
        session: Box::new(Stub),
        linger: Box::new(Stub),
        net: Box::new(Stub),
        data_dir_override,
    }
}
