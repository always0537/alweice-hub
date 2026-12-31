use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use hub_client::release;
use hub_client::version::Version;

pub const UPDATE_FILE: &str = "update.json";
pub const DEFAULT_FIRST_DELAY: Duration = Duration::from_secs(30);
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

pub fn read_latest(data_dir: &Path) -> Option<Version> {
    let text = std::fs::read_to_string(data_dir.join(UPDATE_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Version::parse(value.as_object()?.get("latest")?.as_str()?)
}

pub fn known_latest(update_check: bool, data_dir: &Path) -> Option<String> {
    update_check
        .then(|| read_latest(data_dir))
        .flatten()
        .map(|v| v.to_string())
}

pub fn is_newer(a: &str, b: &str) -> bool {
    matches!((Version::parse(a), Version::parse(b)), (Some(a), Some(b)) if a > b)
}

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

#[cfg(any(test, feature = "test-hooks"))]
pub fn check_delay_text(text: &str) -> Option<Duration> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().map(Duration::from_secs)
}

pub fn address(update_check: bool, latest_url: Option<String>) -> Option<String> {
    latest_url.filter(|_| update_check)
}

pub fn check(latest_url: &str, data_dir: &Path, log_error: impl Fn(&str)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    match release::latest_version_from(latest_url, release::LATEST_TIMEOUTS) {
        Ok(latest) => {
            if let Err(e) = write_latest(data_dir, &latest) {
                log_error(&format!("Cannot write update.json: {e}"));
            }
        }
        Err(e) => log_error(&format!("Update check failed: {e}")),
    }
}

pub fn spawn(
    latest_url: String,
    data_dir: PathBuf,
    first_delay: Duration,
    log_error: impl Fn(&str) + Send + 'static,
) {
    std::thread::spawn(move || {
        check_loop(
            first_delay,
            CHECK_EVERY,
            |d| {
                std::thread::sleep(d);
                true
            },
            || check(&latest_url, &data_dir, &log_error),
        );
    });
}

#[cfg(test)]
mod tests;
