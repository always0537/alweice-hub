//! Test switches are files, not environment variables: a core started by systemd or a Run value
//! does not get the test's environment.

#[cfg(feature = "test-hooks")]
use std::path::{Path, PathBuf};

#[cfg(feature = "test-hooks")]
pub fn sidecar(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".");
    name.push(ending);
    PathBuf::from(name)
}

#[cfg(feature = "test-hooks")]
fn test_version(exe: &Path) -> Option<String> {
    std::fs::read_to_string(sidecar(exe, "test-version"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn current() -> String {
    #[cfg(feature = "test-hooks")]
    if let Some(v) = std::env::current_exe().ok().and_then(|e| test_version(&e)) {
        return v;
    }
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn fail_serve() -> bool {
    #[cfg(feature = "test-hooks")]
    return std::env::current_exe().is_ok_and(|e| sidecar(&e, "test-fail-serve").is_file());
    #[cfg(not(feature = "test-hooks"))]
    false
}

#[cfg(feature = "test-hooks")]
pub fn bump_db() -> bool {
    std::env::current_exe().is_ok_and(|e| sidecar(&e, "test-bump-db").is_file())
}

pub fn check_delay() -> Option<std::time::Duration> {
    #[cfg(feature = "test-hooks")]
    return std::env::current_exe()
        .ok()
        .and_then(|e| std::fs::read_to_string(sidecar(&e, "test-check-delay")).ok())
        .and_then(|text| crate::update_check::check_delay_text(&text));
    #[cfg(not(feature = "test-hooks"))]
    None
}

#[cfg(feature = "test-hooks")]
pub fn reported() -> Option<String> {
    let v = current();
    (v != env!("CARGO_PKG_VERSION")).then_some(v)
}

#[cfg(feature = "test-hooks")]
const SIDECARS: [&str; 6] = [
    "test-version",
    "test-fail-serve",
    "test-latest-url",
    "test-update-key",
    "test-check-delay",
    "test-bump-db",
];

pub fn sidecar_names(exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    #[cfg(feature = "test-hooks")]
    return SIDECARS.iter().map(|e| sidecar(exe, e)).collect();
    #[cfg(not(feature = "test-hooks"))]
    {
        let _ = exe;
        Vec::new()
    }
}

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
