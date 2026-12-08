//! `alweice-hub serve`: the core in the foreground. `start` and login start run it too, in the
//! background, with `--data-dir`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use hub_core::clock::SystemClock;
use hub_core::server::TestHooks;
use hub_core::startup::{self, ServeOptions, StartError};

use crate::paths;
use crate::update_check;

/// The `HUB_TEST_*` switches the core reads (test builds only).
#[cfg(feature = "test-hooks")]
fn hooks() -> TestHooks {
    TestHooks {
        hang: std::env::var_os("HUB_TEST_HANG").is_some_and(|v| !v.is_empty()),
        version: crate::version::reported(),
    }
}

#[cfg(not(feature = "test-hooks"))]
fn hooks() -> TestHooks {
    TestHooks::default()
}

/// `HUB_TEST_REPORT_CONSOLE=<file>`: writes `console=<true|false>` there, so a test can see
/// whether Windows gave the core a console window.
#[cfg(feature = "test-hooks")]
fn report_console() {
    if let Some(file) = std::env::var_os("HUB_TEST_REPORT_CONSOLE").filter(|v| !v.is_empty()) {
        let _ = std::fs::write(
            file,
            format!("console={}", hub_platform::has_console_window()),
        );
    }
}

#[cfg(not(feature = "test-hooks"))]
fn report_console() {}

/// Says why the start failed, on stderr and in `logs/core.log`, and picks the exit code (3:
/// starting again would fail the same way).
fn start_failed(data_dir: &Path, err: &StartError) -> ExitCode {
    eprintln!("{err}");
    startup::log_start_failure(data_dir, err);
    ExitCode::from(err.exit_code())
}

pub fn run(port: Option<u16>, web_dir: Option<PathBuf>, data_dir: Option<PathBuf>) -> ExitCode {
    report_console();
    if crate::version::fail_serve() {
        eprintln!("serve fails on purpose (test-fail-serve next to the executable)");
        return ExitCode::FAILURE;
    }
    let platform = hub_platform::native();
    let data_dir = match paths::data_dir_or(&*platform, data_dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // Only the agent routes need it; with HUB_DATA_DIR set the core runs without one.
    let home = paths::home_dir(&*platform).ok();
    let web_dir = web_dir.unwrap_or_else(paths::default_web_dir);
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Cannot start: {e}");
            hub_core::log::Log::new(&data_dir).error(&format!("Start failed: {e}"));
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let opts = ServeOptions {
            data_dir: data_dir.clone(),
            port,
            web_dir,
            home,
            search_path: paths::search_path(),
            hooks: hooks(),
        };
        // Listen for Ctrl+C before core.json exists and the address is printed.
        let shutdown = platform.wait_for_shutdown();
        let running = match startup::start(opts, &*platform, Arc::new(SystemClock)).await {
            Ok(r) => r,
            Err(e) => return start_failed(&data_dir, &e),
        };
        println!("Alweice Hub is running at {}", running.url());
        if !running.web_found() {
            println!(
                "Web app not found at {}; only the API is available.",
                running.web_dir().display()
            );
        }
        // A test build without `.test-latest-url` has nowhere to ask, so it does not check.
        if running.update_check() && hub_client::release::latest_url().is_some() {
            let log_dir = data_dir.clone();
            update_check::spawn(
                data_dir.clone(),
                crate::version::check_delay().unwrap_or(update_check::DEFAULT_FIRST_DELAY),
                move |msg| hub_core::log::Log::new(&log_dir).error(msg),
            );
        }
        match running.run_until(shutdown).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        }
    })
}
