//! This executable's version, and the sidecar files test builds read next to the executable.
//!
//! A test build reads `<executable>.test-version` (for example `alweice-hub.exe.test-version`
//! holding `0.0.2`) and uses it everywhere a version counts: `--version`, `GET /api/hub`, what
//! `install` takes as its own version and writes to `bin/VERSION`. `<executable>.test-fail-serve`
//! makes `serve` exit with 1 at once; `<executable>.test-bump-db` makes `serve` upgrade `hub.db`,
//! raise its version by one more and exit with 1 (3 when the database is already newer), so a
//! test can see a failed update put the database back. `<executable>.test-check-delay` holds how
//! many seconds the core waits before its first update check instead of 30.
//! `<executable>.test-latest-url` (the address `latest.json` is read from) and
//! `<executable>.test-update-key` (the key Releases are checked with) are read in
//! `hub_client::release`. `install` moves all of them with the executable. Files, not
//! environment variables: a core started by systemd or a Run value does not get the test's
//! environment. A release build reads none of them.

#[cfg(feature = "test-hooks")]
use std::path::{Path, PathBuf};

/// `<exe>.<ending>`.
#[cfg(feature = "test-hooks")]
pub fn sidecar(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".");
    name.push(ending);
    PathBuf::from(name)
}

/// The version `exe` would report: its `.test-version` in a test build, when there is one.
#[cfg(feature = "test-hooks")]
fn test_version(exe: &Path) -> Option<String> {
    std::fs::read_to_string(sidecar(exe, "test-version"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// This executable's version.
pub fn current() -> String {
    #[cfg(feature = "test-hooks")]
    if let Some(v) = std::env::current_exe().ok().and_then(|e| test_version(&e)) {
        return v;
    }
    env!("CARGO_PKG_VERSION").to_string()
}

/// A test build with `<exe>.test-fail-serve` next to it: `serve` fails at once.
pub fn fail_serve() -> bool {
    #[cfg(feature = "test-hooks")]
    return std::env::current_exe().is_ok_and(|e| sidecar(&e, "test-fail-serve").is_file());
    #[cfg(not(feature = "test-hooks"))]
    false
}

/// `<exe>.test-bump-db` is next to this executable: `serve` upgrades `hub.db`, raises its version
/// by one and fails. Only in test builds, as is the code that reads it.
#[cfg(feature = "test-hooks")]
pub fn bump_db() -> bool {
    std::env::current_exe().is_ok_and(|e| sidecar(&e, "test-bump-db").is_file())
}

/// A test build with a valid `<exe>.test-check-delay` next to it: how long the core waits before
/// its first update check. `None` otherwise (and always in a release build).
pub fn check_delay() -> Option<std::time::Duration> {
    #[cfg(feature = "test-hooks")]
    return std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::read_to_string(sidecar(&e, "test-check-delay")).ok())
        .and_then(|text| crate::update_check::check_delay_text(&text));
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// The version for `GET /api/hub` when it is not the package's.
#[cfg(feature = "test-hooks")]
pub fn reported() -> Option<String> {
    let v = current();
    (v != env!("CARGO_PKG_VERSION")).then_some(v)
}

/// The sidecar files' endings (test builds).
#[cfg(feature = "test-hooks")]
const SIDECARS: [&str; 6] = [
    "test-version",
    "test-fail-serve",
    "test-latest-url",
    "test-update-key",
    "test-check-delay",
    "test-bump-db",
];

/// Every sidecar file `exe` could have, present or not (none in a release build): `install`
/// treats them as part of the executable.
pub fn sidecar_names(exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    #[cfg(feature = "test-hooks")]
    return SIDECARS.iter().map(|e| sidecar(exe, e)).collect();
    #[cfg(not(feature = "test-hooks"))]
    {
        let _ = exe;
        Vec::new()
    }
}

/// Copies `from`'s sidecar files to `to`'s names (nothing in a release build).
pub fn copy_sidecars(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    for (src, dst) in sidecar_names(from).into_iter().zip(sidecar_names(to)) {
        if src.is_file() {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
