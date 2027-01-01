use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use hub_platform::Platform;

const DATA_DIR_NAME: &str = ".alweice-hub";
const WEB_DIR_NAME: &str = "alweice-web";
const EXE_NAME: &str = "alweice-hub";
const WEB_VERSION_FILE: &str = "version.txt";

fn non_empty_env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

pub fn home_dir(platform: &dyn Platform) -> io::Result<PathBuf> {
    #[cfg(feature = "test-hooks")]
    if let Some(home) = non_empty_env("HUB_TEST_HOME") {
        return Ok(PathBuf::from(home));
    }
    platform.home_dir()
}

pub fn data_dir_or(platform: &dyn Platform, given: Option<PathBuf>) -> io::Result<PathBuf> {
    data_dir_from(platform, given, non_empty_env("HUB_DATA_DIR"))
}

fn data_dir_from(
    platform: &dyn Platform,
    given: Option<PathBuf>,
    from_env: Option<OsString>,
) -> io::Result<PathBuf> {
    let dir = match given.or_else(|| from_env.map(PathBuf::from)) {
        Some(dir) => dir,
        None => home_dir(platform)?.join(DATA_DIR_NAME),
    };
    tidy(&dir)
}

pub fn tidy(dir: &Path) -> io::Result<PathBuf> {
    Ok(std::path::absolute(dir)?.components().collect())
}

pub fn data_dir(platform: &dyn Platform) -> io::Result<PathBuf> {
    data_dir_or(platform, None)
}

pub fn bin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin")
}

pub fn installed_exe(data_dir: &Path) -> PathBuf {
    exe_in(&bin_dir(data_dir))
}

pub fn exe_in(dir: &Path) -> PathBuf {
    dir.join(format!("{EXE_NAME}{}", std::env::consts::EXE_SUFFIX))
}

pub fn installed_web_dir(data_dir: &Path) -> PathBuf {
    bin_dir(data_dir).join(WEB_DIR_NAME)
}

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

pub fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("core.log")
}

pub fn default_web_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(WEB_DIR_NAME)))
        .unwrap_or_else(|| PathBuf::from(WEB_DIR_NAME))
}

pub fn search_path() -> Option<OsString> {
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("HUB_TEST_PATH") {
        return Some(path);
    }
    None
}

#[cfg(test)]
mod tests;
