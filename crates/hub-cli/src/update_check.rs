//! `update.json` in the data folder: the latest release the core last found, `{"latest":"0.4.0"}`.
//! The core writes it; `status` reads it and never goes to the network itself. Anything it cannot
//! understand counts as no file at all.

use std::path::Path;

use hub_client::version::Version;

pub const UPDATE_FILE: &str = "update.json";

/// The `latest` in `<data_dir>/update.json`; `None` when the file is missing, unreadable, not a
/// JSON object, has no string `latest`, or that is not a valid version.
pub fn read_latest(data_dir: &Path) -> Option<Version> {
    let text = std::fs::read_to_string(data_dir.join(UPDATE_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Version::parse(value.as_object()?.get("latest")?.as_str()?)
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

#[cfg(test)]
mod tests;
