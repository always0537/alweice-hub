//! Where things are: the data folder, the installed executable, the web app folder, the home
//! folder.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use hub_platform::Platform;

const DATA_DIR_NAME: &str = ".alweice-hub";
const WEB_DIR_NAME: &str = "alweice-web";
const EXE_NAME: &str = "alweice-hub";
/// The web app's version, next to its `index.html` (the release packaging writes it).
const WEB_VERSION_FILE: &str = "version.txt";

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

/// `given` (`serve --data-dir`), otherwise `HUB_DATA_DIR`, otherwise `~/.alweice-hub`; made
/// absolute (against the current folder) without touching the file system, because it is
/// passed to processes that run in another folder and written into login start items.
pub fn data_dir_or(platform: &dyn Platform, given: Option<PathBuf>) -> io::Result<PathBuf> {
    let dir = match given.or_else(|| non_empty_env("HUB_DATA_DIR").map(PathBuf::from)) {
        Some(dir) => dir,
        None => home_dir(platform)?.join(DATA_DIR_NAME),
    };
    // Rebuilt from its parts: no trailing separator (`D:\hub\` becomes `D:\hub`).
    Ok(std::path::absolute(dir)?.components().collect())
}

/// `HUB_DATA_DIR`, otherwise `~/.alweice-hub`.
pub fn data_dir(platform: &dyn Platform) -> io::Result<PathBuf> {
    data_dir_or(platform, None)
}

/// `<data folder>/bin`, where the installer puts the executable and the web app.
pub fn bin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin")
}

/// `<data folder>/bin/alweice-hub` (`.exe` on Windows): what login start runs.
pub fn installed_exe(data_dir: &Path) -> PathBuf {
    exe_in(&bin_dir(data_dir))
}

/// `<dir>/alweice-hub` (`.exe` on Windows): the executable's own name, also in `update/`.
pub fn exe_in(dir: &Path) -> PathBuf {
    dir.join(format!("{EXE_NAME}{}", std::env::consts::EXE_SUFFIX))
}

/// `<data folder>/bin/alweice-web`.
pub fn installed_web_dir(data_dir: &Path) -> PathBuf {
    bin_dir(data_dir).join(WEB_DIR_NAME)
}

/// Whether the installed web app has an `index.html`, and its `version.txt` when there is one.
pub fn installed_web(data_dir: &Path) -> (bool, Option<String>) {
    let dir = installed_web_dir(data_dir);
    if !dir.join("index.html").is_file() {
        return (false, None);
    }
    let version = std::fs::read_to_string(dir.join(WEB_VERSION_FILE))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    (true, version)
}

/// `logs/core.log` in the data folder.
pub fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("core.log")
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
