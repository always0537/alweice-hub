//! `update.json` in the data folder: the latest release the core last found, `{"latest":"0.4.0"}`.
//! The core writes it; `status` reads it and never goes to the network itself. Anything it cannot
//! understand counts as no file at all.
//!
//! The core checks regularly in a background thread of its own, and when the web app asks it to.
//! Both are apart from the API's runtime, so a check that hangs or fails never holds up another
//! request. A check writes nothing to stdout or stderr; what it has to say goes to the log through
//! the function the core hands it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use hub_client::version::Version;

pub const UPDATE_FILE: &str = "update.json";
/// How long the core waits after starting before the first check.
pub const DEFAULT_FIRST_DELAY: Duration = Duration::from_secs(30);
/// How long it waits between checks.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// The `latest` in `<data_dir>/update.json`; `None` when the file is missing, unreadable, not a
/// JSON object, has no string `latest`, or that is not a valid version.
pub fn read_latest(data_dir: &Path) -> Option<Version> {
    let text = std::fs::read_to_string(data_dir.join(UPDATE_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Version::parse(value.as_object()?.get("latest")?.as_str()?)
}

/// The latest version the core offers to update to: `latest` from `update.json` while the update
/// check is on; `None` otherwise.
pub fn known_latest(update_check: bool, data_dir: &Path) -> Option<String> {
    update_check
        .then(|| read_latest(data_dir))
        .flatten()
        .map(|v| v.to_string())
}

/// Whether `a` is a newer version than `b`; `false` when either is not a version.
pub fn is_newer(a: &str, b: &str) -> bool {
    matches!((Version::parse(a), Version::parse(b)), (Some(a), Some(b)) if a > b)
}

/// The version `status` tells about: `latest` when the update check is on and `latest` is newer
/// than the installed version (`bin/VERSION`); `None` otherwise, also when either cannot be read.
pub fn new_version(
    update_check: bool,
    latest: Option<Version>,
    installed: Option<&str>,
) -> Option<Version> {
    if !update_check {
        return None;
    }
    let latest = latest?;
    let installed = Version::parse(installed?)?;
    (latest > installed).then_some(latest)
}

/// Writes `{"latest":"<latest>"}` to `<data_dir>/update.json` through a temporary file and a
/// rename, so a reader never sees half a file.
pub fn write_latest(data_dir: &Path, latest: &Version) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&serde_json::json!({ "latest": latest.to_string() }))
        .map_err(io::Error::other)?;
    bytes.push(b'\n');
    let file = data_dir.join(UPDATE_FILE);
    let tmp = data_dir.join(format!("{UPDATE_FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Waits `first_delay`, then checks and waits `every`, again and again; stops when `sleep`
/// returns `false`. `sleep` and `check` are given so a test can run it without waiting.
fn check_loop(
    first_delay: Duration,
    every: Duration,
    mut sleep: impl FnMut(Duration) -> bool,
    mut check: impl FnMut(),
) {
    if !sleep(first_delay) {
        return;
    }
    loop {
        check();
        if !sleep(every) {
            return;
        }
    }
}

/// The contents of `.test-check-delay`: whole seconds, surrounding whitespace allowed; `None`
/// for anything else.
#[cfg(any(test, feature = "test-hooks"))]
pub fn check_delay_text(text: &str) -> Option<Duration> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().map(Duration::from_secs)
}

/// Looks for the latest release once. A found version is written to `update.json`; a failed check
/// or write is passed to `log_error` and leaves `update.json` as it was. One at a time: a check
/// asked for may meet the background thread's, and both write the same temporary file.
pub fn check(data_dir: &Path, log_error: impl Fn(&str)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    match hub_client::release::latest_version() {
        Ok(latest) => {
            if let Err(e) = write_latest(data_dir, &latest) {
                log_error(&format!("Cannot write update.json: {e}"));
            }
        }
        Err(e) => log_error(&format!("Update check failed: {e}")),
    }
}

/// Starts the background thread that checks for the latest release: after `first_delay`, then
/// every `CHECK_EVERY`. The thread is never joined: it ends with the process.
pub fn spawn(data_dir: PathBuf, first_delay: Duration, log_error: impl Fn(&str) + Send + 'static) {
    std::thread::spawn(move || {
        check_loop(
            first_delay,
            CHECK_EVERY,
            |d| {
                std::thread::sleep(d);
                true
            },
            || check(&data_dir, &log_error),
        );
    });
}

#[cfg(test)]
mod tests;
