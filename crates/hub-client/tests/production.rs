#![cfg(not(feature = "test-hooks"))]
//! A release build (no `test-hooks`) ignores every test switch: with the sidecar files next to
//! the executable and `HUB_TEST_RELEASE_BASE` set, the latest-version address, the update key
//! and the download base are still the built-in ones. `cargo xtask ci` runs this file in its
//! `cargo test (release build)` step; with `test-hooks` it has no tests.

use std::path::PathBuf;
use std::process::Command;

use hub_client::release::{
    PRODUCTION_LATEST_URL, PRODUCTION_RELEASE_BASE, PUBLIC_KEY, base_url, latest_url,
    update_public_key,
};

/// Written literally: a release build has no constants for the test switches.
const HELPER_ENV: &str = "HUB_TEST_HELPER";
const RELEASE_BASE_ENV: &str = "HUB_TEST_RELEASE_BASE";

/// The test switches a test build would read, as `<this test executable>.<ending>` files;
/// removed when dropped (also on a panic).
struct Sidecars(Vec<PathBuf>);

impl Sidecars {
    fn write(files: &[(&str, &str)]) -> Sidecars {
        let exe = std::env::current_exe().unwrap();
        let mut written = Sidecars(Vec::new());
        for (ending, text) in files {
            let mut name = exe.clone().into_os_string();
            name.push(format!(".{ending}"));
            let path = PathBuf::from(name);
            std::fs::write(&path, text).unwrap();
            written.0.push(path);
        }
        written
    }
}

impl Drop for Sidecars {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Run by `release_build_ignores_test_switches` in a child process, with the switches set.
/// Does nothing in a normal test run. Sends no request.
#[test]
fn helper_production_values() {
    if std::env::var_os(HELPER_ENV).is_none() {
        return;
    }
    assert_eq!(latest_url(), Some(PRODUCTION_LATEST_URL.to_string()));
    assert_eq!(update_public_key(), Some(PUBLIC_KEY));
    assert_eq!(base_url().unwrap(), PRODUCTION_RELEASE_BASE);
    println!("production values");
}

#[test]
fn release_build_ignores_test_switches() {
    assert_eq!(
        PRODUCTION_LATEST_URL,
        "https://always0537.github.io/alweice-hub/latest.json"
    );
    let _sidecars = Sidecars::write(&[
        ("test-latest-url", "http://127.0.0.1:9/latest.json"),
        ("test-update-key", &"11".repeat(32)),
        ("test-check-delay", "1"),
        ("test-bump-db", ""),
    ]);
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["helper_production_values", "--exact", "--nocapture"])
        .env(HELPER_ENV, "production-values")
        .env(RELEASE_BASE_ENV, "http://127.0.0.1:9")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.trim_end().ends_with("production values")),
        "{stdout}"
    );
}
