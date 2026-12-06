//! `start`: the core as a detached background process running from the `runtime/` copy.

use std::path::Path;
use std::time::{Duration, Instant};

use hub_core::runtime::{self, clean_runtime, ensure_runtime_copy};
use hub_core::{PROBE_TIMEOUT, Probe, log, probe};
use hub_platform::{AutostartState, Platform};

use crate::autostart::repoint_autostart;
use crate::common::{log_path, query_npm, run_args, url};
use crate::out::{err, out};

/// The whole `start` gives up after this, counted from when it began.
const START_LIMIT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(500);

fn failed(platform: &Platform, data_dir: &Path, port: u16, reason: &str) -> i32 {
    log::append(platform, "cli", reason);
    err(&format!(
        "The core did not start on port {port}. See {}",
        log_path(platform, data_dir).display()
    ));
    1
}

pub async fn start(platform: &Platform, data_dir: &Path, port: u16) -> i32 {
    let began = Instant::now();
    match probe(platform, port, PROBE_TIMEOUT, data_dir).await {
        Probe::Running(_) => {
            out(&format!("Already running: {}", url(port)));
            return 0;
        }
        Probe::Foreign(_) => {
            err(&format!("Port {port} is used by another program."));
            return 1;
        }
        Probe::Stopped => {}
    }

    let dir = match ensure_runtime_copy(platform, data_dir) {
        Ok(dir) => dir,
        Err(e) => {
            let target = runtime::version_dir(data_dir);
            log::append(
                platform,
                "cli",
                &format!("could not prepare {}: {e}", target.display()),
            );
            err(&format!(
                "Could not prepare {}: {e}. See {}",
                target.display(),
                log_path(platform, data_dir).display()
            ));
            return 1;
        }
    };
    let exe = dir.join(platform.paths.background_exe_name());
    let pid = match platform.processes.spawn_detached(&exe, &run_args(port)) {
        Ok(pid) => pid,
        Err(e) => {
            return failed(
                platform,
                data_dir,
                port,
                &format!("could not start {}: {e}", exe.display()),
            );
        }
    };

    loop {
        let left = START_LIMIT.saturating_sub(began.elapsed());
        if left.is_zero() {
            return failed(
                platform,
                data_dir,
                port,
                &format!(
                    "the core (pid {pid}) did not answer on port {port} within {} s",
                    START_LIMIT.as_secs()
                ),
            );
        }
        if !platform.processes.is_alive(pid) {
            return failed(
                platform,
                data_dir,
                port,
                &format!("the core (pid {pid}) exited before answering on port {port}"),
            );
        }
        if let Probe::Running(_) = probe(platform, port, PROBE_TIMEOUT.min(left), data_dir).await {
            break;
        }
        tokio::time::sleep(POLL_INTERVAL.min(START_LIMIT.saturating_sub(began.elapsed()))).await;
    }

    out(&format!("Running: {}", url(port)));
    repoint_autostart(platform, data_dir);
    match query_npm(platform) {
        Some(AutostartState::Registered { argv, .. }) => {
            clean_runtime(platform, data_dir, argv.first().map(Path::new));
        }
        Some(_) => clean_runtime(platform, data_dir, None),
        // Without knowing what the login item runs, any old copy might be the one it needs.
        None => log::append(
            platform,
            "cli",
            "left old copies in place: the login item could not be read",
        ),
    }
    0
}
