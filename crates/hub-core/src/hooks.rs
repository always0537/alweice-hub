//! Switches for tests, read from HUB_TEST_* environment variables. Compiled only with the
//! `test-hooks` feature, which release builds never enable.

use std::path::PathBuf;
use std::sync::OnceLock;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// HUB_TEST_HANG_FILE: while this file exists, every request hangs forever.
pub fn hang_file() -> Option<PathBuf> {
    env_path("HUB_TEST_HANG_FILE")
}

/// HUB_TEST_PANIC_FILE: when this file exists as the server task starts, the task deletes it and
/// panics.
pub fn panic_file() -> Option<PathBuf> {
    env_path("HUB_TEST_PANIC_FILE")
}

/// HUB_TEST_VERSION: the version to report instead of the real one.
pub fn version() -> Option<&'static str> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            std::env::var("HUB_TEST_VERSION")
                .ok()
                .filter(|v| !v.is_empty())
        })
        .as_deref()
}
