//! `alweice-hub serve`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use hub_core::clock::SystemClock;
use hub_core::startup::{self, ServeOptions};

use crate::paths;

pub fn run(port: u16, web_dir: Option<PathBuf>) -> ExitCode {
    let platform = hub_platform::native();
    let data_dir = match paths::data_dir(&*platform) {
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
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let opts = ServeOptions {
            data_dir,
            port: Some(port),
            web_dir,
            home,
            search_path: paths::search_path(),
            hooks: Default::default(),
        };
        // Listen for Ctrl+C before core.json exists and the address is printed.
        let shutdown = platform.wait_for_shutdown();
        let running = match startup::start(opts, &*platform, Arc::new(SystemClock)).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        println!("Alweice Hub is running at {}", running.url());
        if !running.web_found() {
            println!(
                "Web app not found at {}; only the API is available.",
                running.web_dir().display()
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
