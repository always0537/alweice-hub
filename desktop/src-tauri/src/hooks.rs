//! Switches for tests, read from HUB_TEST_* environment variables. Compiled only with the
//! `test-hooks` feature, which release builds never enable.

/// HUB_TEST_DEFAULT_PORT: the port tried first instead of 7800.
pub fn default_port() -> Option<u16> {
    std::env::var("HUB_TEST_DEFAULT_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p != 0)
}

/// HUB_TEST_IGNORE_QUIT=1: quit intents handed over by another copy are logged and ignored.
pub fn ignore_quit() -> bool {
    std::env::var_os("HUB_TEST_IGNORE_QUIT").is_some_and(|v| v == "1")
}
