//! Windows cannot delete a running executable: a copy in `%TEMP%` deletes it once this process
//! has exited. The copy cannot delete itself; the next `cleanup` does.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hub_client::install_lock::{self, LockError};

use crate::autostart::{self, Ctx};
use crate::manage::{self, StopResult};
use crate::paths;
use crate::web::remove_any;

const CLEANUP_WAIT: Duration = Duration::from_secs(60);
const DELETE_TRIES: Duration = Duration::from_secs(20);

#[derive(Debug)]
struct Failure(&'static str, String);

fn remove_login_start(ctx: &Ctx) -> Result<(), String> {
    autostart::unregister(ctx)?;
    let p = ctx.platform;
    if p.has_run_values() {
        p.run_value_enable_in_task_manager(&ctx.names.run_value)
            .map_err(|e| format!("Could not remove login start: {e}"))?;
    }
    if p.user_unit_exists(&ctx.names.service) {
        p.remove_user_unit(&ctx.names.service)
            .map_err(|e| format!("Could not remove the user service: {e}"))?;
    }
    Ok(())
}

fn inside(path: &Path, folder: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(path).starts_with(canon(folder))
}

fn data_dir_of(target: &Path) -> &Path {
    if target.join(install_lock::LOCK_FILE).exists() {
        return target;
    }
    let Some(parent) = target.parent() else {
        return target;
    };
    if parent.file_name().is_some_and(|n| n == "bin")
        && let Some(data) = parent.parent()
        && data.join(install_lock::LOCK_FILE).exists()
    {
        return data;
    }
    parent
}

fn delete_holding(target: &Path, lock: install_lock::Guard) -> io::Result<()> {
    if !target.join(install_lock::LOCK_FILE).exists() {
        remove_any(target)?;
        drop(lock);
        return Ok(());
    }
    for entry in std::fs::read_dir(target)? {
        let entry = entry?;
        if entry.file_name() != install_lock::LOCK_FILE {
            remove_any(&entry.path())?;
        }
    }
    drop(lock);
    remove_any(target)
}

fn delete(ctx: &Ctx, target: &Path, lock: install_lock::Guard) -> Result<(), String> {
    let p = ctx.platform;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if p.can_delete_running_exe() || !inside(&me, target) {
        return delete_holding(target, lock).map_err(|e| format!("{}: {e}", target.display()));
    }
    let copy = p.copy_self_to_temp().map_err(|e| e.to_string())?;
    let args: Vec<OsString> = vec![
        "cleanup".into(),
        "--wait".into(),
        std::process::id().to_string().into(),
        target.as_os_str().to_os_string(),
    ];
    let cwd = copy
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    p.spawn_detached(&copy, &args, &cwd, &[])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn steps(ctx: &Ctx, purge: bool) -> Result<(), Failure> {
    let lock = match install_lock::acquire(&ctx.data_dir) {
        Ok(lock) => lock,
        Err(LockError::Busy) => return Err(Failure("lock", install_lock::BUSY.to_string())),
        Err(e) => return Err(Failure("lock", e.to_string())),
    };
    match manage::stop_core(ctx, None) {
        StopResult::NotRunning | StopResult::Stale | StopResult::Stopped => {}
        StopResult::OldCore => {
            return Err(Failure(
                "stop",
                "a core started with alweice-hub serve is running; stop it with Ctrl+C in its terminal"
                    .to_string(),
            ));
        }
        StopResult::Failed(pid) => return Err(Failure("stop", pid.to_string())),
    }
    remove_login_start(ctx).map_err(|m| Failure("autostart", m))?;
    let bin = paths::bin_dir(&ctx.data_dir);
    let names = ctx.os_names().map_err(|e| Failure("path", e.to_string()))?;
    ctx.platform
        .user_path_remove(&bin, &ctx.data_dir, &names)
        .map_err(|e| Failure("path", e.to_string()))?;
    let target = if purge { ctx.data_dir.clone() } else { bin };
    delete(ctx, &target, lock).map_err(|m| Failure("files", m))
}

fn failure_text(ctx: &Ctx, failure: &Failure) -> String {
    let log = paths::log_file(&ctx.data_dir);
    match failure {
        Failure("lock", message) if message == install_lock::BUSY => message.clone(),
        Failure("stop", pid) if pid.parse::<u32>().is_ok() => format!(
            "Uninstall stopped: Alweice Hub is still running (pid {pid}). Nothing was removed. \
             Log: {}",
            log.display()
        ),
        Failure(step, reason) => format!(
            "Uninstall failed at {step}: {}. Log: {}",
            reason.trim_end_matches('.'),
            log.display()
        ),
    }
}

pub fn run(ctx: &Ctx, purge: bool) -> ExitCode {
    if !ctx.data_dir.exists() {
        let _ = remove_login_start(ctx);
        if let Ok(names) = ctx.os_names() {
            let _ = ctx.platform.user_path_remove(
                &paths::bin_dir(&ctx.data_dir),
                &ctx.data_dir,
                &names,
            );
        }
        println!(
            "Alweice Hub is not installed: {} does not exist.",
            ctx.data_dir.display()
        );
        return ExitCode::SUCCESS;
    }
    match steps(ctx, purge) {
        Ok(()) => {
            if purge {
                println!("Alweice Hub and its data were removed.");
            } else {
                println!(
                    "Alweice Hub was removed. Your data is still in {}; delete that folder, or run \
                     the install command again to use it.",
                    ctx.data_dir.display()
                );
            }
            if let Ok(user) = ctx.platform.current_user_name() {
                println!("{}", ctx.platform.linger_left_message(&user));
            }
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("{}", failure_text(ctx, &failure));
            ExitCode::FAILURE
        }
    }
}

pub fn cleanup(ctx_platform: &dyn hub_platform::Platform, pid: u32, path: PathBuf) -> ExitCode {
    ctx_platform.remove_old_cleanup_copies();
    let deadline = Instant::now() + CLEANUP_WAIT;
    while ctx_platform.is_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let deadline = Instant::now() + DELETE_TRIES;
    loop {
        let done = match install_lock::acquire(data_dir_of(&path)) {
            Ok(lock) => delete_holding(&path, lock).is_ok(),
            Err(LockError::Busy) => return ExitCode::FAILURE,
            Err(_) => false,
        };
        if done {
            return ExitCode::SUCCESS;
        }
        if Instant::now() >= deadline {
            return ExitCode::FAILURE;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests;
