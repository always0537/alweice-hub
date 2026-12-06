//! `--after-pid`: wait for the copy the watchdog replaces, and end it if it does not go.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use hub_platform::Platform;

use crate::launch::AfterPid;

pub const WAIT: Duration = Duration::from_secs(10);
/// How far the OS's creation time may be from the recorded one and still be the same process.
pub const START_TOLERANCE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, PartialEq, Eq)]
pub enum AfterPidResult {
    Ended,
    Killed,
    /// Still running, but not provably this app's earlier copy.
    LeftAlone,
}

fn close_in_time(a: SystemTime, b: SystemTime) -> bool {
    let diff = a.duration_since(b).unwrap_or_else(|e| e.duration());
    diff <= START_TOLERANCE
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The process is alive, the OS created it within 10 s of the recorded time, and it runs
/// `exe`.
pub fn is_same_app(platform: &Platform, pid: u32, started: SystemTime, exe: &Path) -> bool {
    platform.processes.is_alive(pid)
        && platform
            .processes
            .start_time(pid)
            .is_some_and(|t| close_in_time(t, started))
        && platform
            .processes
            .exe_path(pid)
            .is_some_and(|p| same_file(&p, exe))
}

pub fn wait_for(
    platform: &Platform,
    after: &AfterPid,
    exe: &Path,
    wait: Duration,
) -> AfterPidResult {
    let began = Instant::now();
    while began.elapsed() < wait {
        if !platform.processes.is_alive(after.pid) {
            return AfterPidResult::Ended;
        }
        std::thread::sleep(POLL);
    }
    let Some(started) = after.started() else {
        return AfterPidResult::LeftAlone;
    };
    if !is_same_app(platform, after.pid, started, exe) {
        return if platform.processes.is_alive(after.pid) {
            AfterPidResult::LeftAlone
        } else {
            AfterPidResult::Ended
        };
    }
    if platform.processes.kill_force(after.pid).is_err() {
        return AfterPidResult::LeftAlone;
    }
    // TerminateProcess returns before the process is gone; until it is, it still holds the
    // single-instance lock this copy is about to ask for.
    let began = Instant::now();
    while platform.processes.is_alive(after.pid) && began.elapsed() < WAIT {
        std::thread::sleep(POLL);
    }
    if platform.processes.is_alive(after.pid) {
        AfterPidResult::LeftAlone
    } else {
        AfterPidResult::Killed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;
    use std::path::PathBuf;

    fn fake() -> (FakeState, Platform) {
        let state = FakeState::new(PathBuf::from("home"));
        let platform = Platform::fake(state.clone());
        (state, platform)
    }

    fn after(pid: u32, t: SystemTime) -> AfterPid {
        AfterPid {
            pid,
            started_at: hub_core::time::format_time(t),
        }
    }

    #[test]
    fn a_gone_process_is_not_waited_for() {
        let (_, p) = fake();
        let exe = std::env::current_exe().unwrap();
        let r = wait_for(&p, &after(42, SystemTime::now()), &exe, WAIT);
        assert_eq!(r, AfterPidResult::Ended);
    }

    #[test]
    fn the_same_app_is_killed_after_the_wait() {
        let (state, p) = fake();
        let exe = std::env::current_exe().unwrap();
        let t = SystemTime::now();
        state.add_process(42, exe.clone(), t);
        let r = wait_for(
            &p,
            &after(42, t + Duration::from_secs(5)),
            &exe,
            Duration::ZERO,
        );
        assert_eq!(r, AfterPidResult::Killed);
        assert_eq!(state.killed(), vec![42]);
    }

    #[test]
    fn another_start_time_or_program_is_left_alone() {
        let (state, p) = fake();
        let exe = std::env::current_exe().unwrap();
        let t = SystemTime::now();
        state.add_process(42, exe.clone(), t);
        let r = wait_for(
            &p,
            &after(42, t + Duration::from_secs(3600)),
            &exe,
            Duration::ZERO,
        );
        assert_eq!(r, AfterPidResult::LeftAlone);
        state.add_process(43, PathBuf::from(r"C:\Windows\System32\PING.EXE"), t);
        let r = wait_for(&p, &after(43, t), &exe, Duration::ZERO);
        assert_eq!(r, AfterPidResult::LeftAlone);
        assert!(state.killed().is_empty());
    }
}
