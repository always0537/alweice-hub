//! Where things are: the data folder, the web app folder, the home folder.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

use hub_platform::Platform;

pub const DEFAULT_PORT: u16 = 7800;
const DATA_DIR_NAME: &str = ".alweice-hub";
const WEB_DIR_NAME: &str = "alweice-web";

fn non_empty_env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// The home folder; with the `test-hooks` feature `HUB_TEST_HOME` replaces it.
pub fn home_dir(platform: &dyn Platform) -> io::Result<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if let Some(home) = non_empty_env("HUB_TEST_HOME") {
        return Ok(PathBuf::from(home));
    }
    platform.home_dir()
}

/// `HUB_DATA_DIR`, otherwise `~/.alweice-hub`.
pub fn data_dir(platform: &dyn Platform) -> io::Result<PathBuf> {
    match non_empty_env("HUB_DATA_DIR") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => Ok(home_dir(platform)?.join(DATA_DIR_NAME)),
    }
}

/// `alweice-web/` next to this executable.
pub fn default_web_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(WEB_DIR_NAME)))
        .unwrap_or_else(|| PathBuf::from(WEB_DIR_NAME))
}

/// What replaces PATH when looking for agent CLIs: `HUB_TEST_PATH` with the `test-hooks`
/// feature (the whole value, not added in front); `None` means the real PATH.
pub fn search_path() -> Option<OsString> {
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("HUB_TEST_PATH") {
        return Some(path);
    }
    None
}
