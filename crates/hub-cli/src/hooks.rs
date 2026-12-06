//! Switches for tests, read from HUB_TEST_* environment variables. Compiled only with the
//! `test-hooks` feature, which release builds never enable.

/// HUB_TEST_PID_FILE: `_update-check` writes its pid there as it starts, so a test can see that
/// the detached process ends.
pub fn write_pid_file() {
    if let Some(path) = std::env::var_os("HUB_TEST_PID_FILE").filter(|v| !v.is_empty()) {
        let _ = std::fs::write(path, format!("{}\n", std::process::id()));
    }
}

/// HUB_TEST_DEFAULT_PORT: the desktop app's first port when `desktop.json` records none.
pub fn default_port() -> Option<u16> {
    std::env::var("HUB_TEST_DEFAULT_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p != 0)
}
