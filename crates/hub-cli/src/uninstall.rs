//! `alweice-hub uninstall [--purge]`: stops the core, removes login start and the PATH entry,
//! and deletes `<data folder>/bin/` (with `--purge`, the whole data folder). Without `--purge`
//! the data (database, settings, logs) stays, so installing again picks it up. Linger is left as
//! it is: the user may have turned it on for something else.
//!
//! A running executable cannot be deleted on Windows, and `uninstall` usually is the installed
//! one: it copies itself to `%TEMP%` and starts that copy as `cleanup --wait <its pid> <folder>`,
//! which deletes the folder once this process has exited. The copy cannot delete itself; the
//! next `cleanup` (after an `update` or another uninstall) removes it.
//!
//! One of the two places the CLI changes the data folder itself (with `install.rs`); of the core
//! it uses nothing.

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

/// How long `cleanup` waits for the process it was started for.
const CLEANUP_WAIT: Duration = Duration::from_secs(60);
/// How long `cleanup` keeps trying to delete (a file another process just let go of).
const DELETE_TRIES: Duration = Duration::from_secs(20);

/// A step that failed (`lock`, `stop`, `autostart`, `path`, `files`) and why.
struct Failure(&'static str, String);

fn remove_login_start(ctx: &Ctx) -> Result<(), String> {
    autostart::unregister(ctx)?;
    let p = ctx.platform;
    // What Task Manager keeps for the Run value goes with it.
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

/// Whether `path` is `folder` or inside it.
fn inside(path: &Path, folder: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(path).starts_with(canon(folder))
}

/// The data folder of a `target` that is one of three: the data folder itself (`--purge`, it
/// holds `install.lock`), a file in its `bin/` (`update` on Windows: `bin/<executable>.old`,
/// which may already be gone), or its `bin/`. Told apart by where `install.lock` is, not by
/// whether `target` is a file, so a file someone else deleted still maps to the data folder.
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

/// Deletes `target` while `lock` (the data folder's `install.lock`) is held, so an install
/// started meanwhile is refused instead of losing its new files. The data folder itself: every
/// entry but the lock first, then, the lock let go, the rest.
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

/// Deletes `target` now, or, where this running executable is in it and cannot be deleted,
/// hands it to a cleanup process that deletes it after this one exits (and lets go of `lock`).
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
    match manage::stop_core(ctx) {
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

pub fn run(ctx: &Ctx, purge: bool) -> ExitCode {
    let log = paths::log_file(&ctx.data_dir);
    // Nothing to take a lock in: do not make the folder just to say it is gone. Login start and
    // PATH are cleared all the same, in case they were left behind.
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
        Err(Failure("lock", message)) if message == install_lock::BUSY => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
        Err(Failure("stop", pid)) if pid.parse::<u32>().is_ok() => {
            eprintln!(
                "Uninstall stopped: Alweice Hub is still running (pid {pid}). Nothing was removed. \
                 Log: {}",
                log.display()
            );
            ExitCode::FAILURE
        }
        Err(Failure(step, reason)) => {
            eprintln!(
                "Uninstall failed at {step}: {}. Log: {}",
                reason.trim_end_matches('.'),
                log.display()
            );
            ExitCode::FAILURE
        }
    }
}

/// `cleanup --wait <pid> <path>` (hidden): waits up to a minute for process `pid` to exit, then
/// deletes `path`, trying again for a while when a file is still held. `path` is the data
/// folder, its `bin/` (both from `uninstall`) or a file in `bin/` (from `update`); each is
/// deleted under the data folder's `install.lock`. First it removes the copies earlier cleanups
/// ran from (Windows), which could not delete themselves; that never changes the exit code.
pub fn cleanup(ctx_platform: &dyn hub_platform::Platform, pid: u32, path: PathBuf) -> ExitCode {
    ctx_platform.remove_old_cleanup_copies();
    let deadline = Instant::now() + CLEANUP_WAIT;
    while ctx_platform.is_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    // Under the data folder's install.lock: an install that started meanwhile has it, and its
    // files are left alone.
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
