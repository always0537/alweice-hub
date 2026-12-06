//! Stopping the core: ask first, then force, but only ever a process this user's `core.json`
//! vouches for.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use hub_platform::Platform;

use crate::files::{self, CoreFile};
use crate::{PROBE_TIMEOUT, Probe, STOP_HEADER, http, log, paths, probe, time};

// `stop` has to come back with an answer within the time a user is willing to wait, also for a
// core that accepts connections but never answers: 2 + 3 + 5 + 5 + 5 s at most.
const STOP_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const PORT_FREE_WAIT: Duration = Duration::from_secs(5);
const PORT_POLL: Duration = Duration::from_millis(500);
const EXIT_WAIT: Duration = Duration::from_secs(5);
const EXIT_POLL: Duration = Duration::from_millis(200);
const FORCED_WAIT: Duration = Duration::from_secs(5);
/// How far the OS-recorded start time may be from `startedAt`; more means the pid was reused.
const START_TIME_TOLERANCE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopResult {
    pub ok: bool,
    pub message: String,
}

fn ok(message: impl Into<String>) -> StopResult {
    StopResult {
        ok: true,
        message: message.into(),
    }
}

/// `record` describes the process `start_time` belongs to: same port, the pid the core reported
/// (when known), and a start time within ten seconds.
pub fn record_matches(
    record: &CoreFile,
    port: u16,
    expected_pid: Option<u32>,
    start_time: Option<SystemTime>,
) -> bool {
    if record.port != port || expected_pid.is_some_and(|pid| pid != record.pid) {
        return false;
    }
    let (Some(actual), Some(recorded)) = (start_time, time::parse_time(&record.started_at)) else {
        return false;
    };
    let diff = actual
        .duration_since(recorded)
        .unwrap_or_else(|e| e.duration());
    diff <= START_TIME_TOLERANCE
}

/// The pid in this user's `core.json` when it may be killed.
fn verified_pid(
    platform: &Platform,
    data_dir: &Path,
    port: u16,
    expected_pid: Option<u32>,
) -> Option<u32> {
    let record = files::read_core_file(data_dir)?;
    let start_time = platform.processes.start_time(record.pid);
    record_matches(&record, port, expected_pid, start_time).then_some(record.pid)
}

async fn wait_port_free(platform: &Platform, port: u16, data_dir: &Path, limit: Duration) -> bool {
    let began = Instant::now();
    loop {
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return false;
        }
        if probe(platform, port, PROBE_TIMEOUT.min(left), data_dir).await == Probe::Stopped {
            return true;
        }
        tokio::time::sleep(PORT_POLL.min(limit.saturating_sub(began.elapsed()))).await;
    }
}

async fn wait_exit(platform: &Platform, pid: u32, limit: Duration) -> bool {
    let began = Instant::now();
    loop {
        if !platform.processes.is_alive(pid) {
            return true;
        }
        if began.elapsed() >= limit {
            return false;
        }
        tokio::time::sleep(EXIT_POLL).await;
    }
}

fn failure(platform: &Platform, data_dir: &Path, port: u16, reason: &str) -> StopResult {
    log::append(platform, "cli", reason);
    let log_path =
        paths::log_file(platform).unwrap_or_else(|_| data_dir.join("logs").join("hub.log"));
    StopResult {
        ok: false,
        message: format!(
            "The core on port {port} did not stop. See {}",
            log_path.display()
        ),
    }
}

async fn force(platform: &Platform, data_dir: &Path, port: u16, pid: u32) -> StopResult {
    if let Err(e) = platform.processes.kill_force(pid) {
        log::append(platform, "cli", &format!("cannot end process {pid}: {e}"));
    }
    let began = Instant::now();
    let gone = wait_exit(platform, pid, FORCED_WAIT).await;
    let left = FORCED_WAIT.saturating_sub(began.elapsed());
    if gone && wait_port_free(platform, port, data_dir, left.max(EXIT_POLL)).await {
        return ok("Stopped (forced).");
    }
    failure(
        platform,
        data_dir,
        port,
        &format!("process {pid} on port {port} was still there after it was ended"),
    )
}

/// `stop`: asks the core on `port` to stop, and ends its process when it does not. Only reports
/// success once the process is gone, not just the port.
pub async fn stop_core(port: u16, platform: &Platform) -> StopResult {
    let data_dir = match paths::data_dir(platform) {
        Ok(dir) => dir,
        Err(e) => {
            return StopResult {
                ok: false,
                message: format!("Cannot find the data folder: {e}"),
            };
        }
    };
    let info = match probe(platform, port, PROBE_TIMEOUT, &data_dir).await {
        Probe::Stopped => return ok("Not running."),
        // A core stuck in a request handler accepts connections but never answers, so it shows
        // up here; core.json tells it apart from another program.
        Probe::Foreign(_) => {
            return match verified_pid(platform, &data_dir, port, None) {
                Some(pid) => force(platform, &data_dir, port, pid).await,
                None => ok(format!(
                    "Not running. Port {port} is used by another program."
                )),
            };
        }
        Probe::Running(info) => info,
    };

    let _ = http::request(
        platform,
        port,
        "POST",
        "/api/hub/stop",
        &[(STOP_HEADER, "1")],
        STOP_REQUEST_TIMEOUT,
    )
    .await;
    if wait_port_free(platform, port, &data_dir, PORT_FREE_WAIT).await
        && wait_exit(platform, info.pid, EXIT_WAIT).await
    {
        return ok("Stopped.");
    }
    match verified_pid(platform, &data_dir, port, Some(info.pid)) {
        Some(pid) => force(platform, &data_dir, port, pid).await,
        None => failure(
            platform,
            &data_dir,
            port,
            &format!(
                "the core (pid {}) did not stop and core.json does not match it",
                info.pid
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(port: u16, at: SystemTime) -> CoreFile {
        CoreFile {
            pid: 4242,
            port,
            started_at: time::format_time(at),
        }
    }

    #[test]
    fn port_must_match() {
        let now = SystemTime::now();
        assert!(!record_matches(&record(7801, now), 7802, None, Some(now)));
        assert!(record_matches(&record(7801, now), 7801, None, Some(now)));
    }

    #[test]
    fn start_time_within_ten_seconds() {
        let at = SystemTime::now();
        let r = record(7801, at);
        assert!(!record_matches(
            &r,
            7801,
            None,
            Some(at + Duration::from_secs(11))
        ));
        assert!(!record_matches(
            &r,
            7801,
            None,
            Some(at - Duration::from_secs(11))
        ));
        assert!(record_matches(
            &r,
            7801,
            None,
            Some(at + Duration::from_secs(9))
        ));
    }

    #[test]
    fn expected_pid_must_match() {
        let now = SystemTime::now();
        let r = record(7801, now);
        assert!(!record_matches(&r, 7801, Some(1), Some(now)));
        assert!(record_matches(&r, 7801, Some(4242), Some(now)));
    }

    #[test]
    fn unknown_start_time_never_matches() {
        assert!(!record_matches(
            &record(7801, SystemTime::now()),
            7801,
            None,
            None
        ));
    }

    #[test]
    fn unreadable_started_at_never_matches() {
        let mut r = record(7801, SystemTime::now());
        r.started_at = "yesterday".to_string();
        assert!(!record_matches(&r, 7801, None, Some(SystemTime::now())));
    }
}
