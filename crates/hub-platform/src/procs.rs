//! Process queries through `sysinfo`, which reads them the same way on every platform.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sysinfo::{
    Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
};

fn one(pid: u32, kind: ProcessRefreshKind) -> Option<System> {
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true, kind);
    Some(sys)
}

/// A zombie (a killed child its parent has not waited for yet) counts as ended in every query.
fn running(sys: &System, pid: u32) -> Option<&Process> {
    sys.process(Pid::from_u32(pid))
        .filter(|p| p.status() != ProcessStatus::Zombie)
}

pub(crate) fn is_alive(pid: u32) -> bool {
    one(pid, ProcessRefreshKind::nothing()).is_some_and(|sys| running(&sys, pid).is_some())
}

pub(crate) fn start_time(pid: u32) -> Option<SystemTime> {
    let sys = one(pid, ProcessRefreshKind::nothing())?;
    let secs = running(&sys, pid)?.start_time();
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

pub(crate) fn exe_path(pid: u32) -> Option<PathBuf> {
    let sys = one(
        pid,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    )?;
    running(&sys, pid)?.exe().map(PathBuf::from)
}

/// Executables of every process that belongs to the current user.
pub(crate) fn exe_paths() -> Vec<PathBuf> {
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_user(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );
    let Some(me) = sysinfo::get_current_pid()
        .ok()
        .and_then(|pid| sys.process(pid))
        .and_then(|p| p.user_id().cloned())
    else {
        return Vec::new();
    };
    sys.processes()
        .values()
        .filter(|p| p.user_id() == Some(&me) && p.status() != ProcessStatus::Zombie)
        .filter_map(|p| p.exe().map(PathBuf::from))
        .collect()
}
