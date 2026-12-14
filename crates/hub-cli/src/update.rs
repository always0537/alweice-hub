//! `alweice-hub update`: asks for the latest release, downloads this platform's executable (and
//! the web app archive when the web app is installed) into `<data folder>/update/`, checks the
//! release signature with the built-in public key and every file's SHA-256, and only then runs the
//! downloaded executable's `install --update`, which swaps itself in, restarts the core and puts
//! everything back when that fails (ADR-03-3). This process never swaps anything itself: the old
//! `update` only talks to the new `install` through `--update` and `--web-archive`.
//!
//! It holds `install.lock` from before it asks for the latest version until it has removed
//! `update/`; `install --update` does not take the lock, because its parent holds it
//! (ADR-03-6). Only the installed executable runs it, so the key releases are checked with is
//! always the installed version's. It does not use the core's crate (AGENTS.md rule 9): what it
//! needs is in `hub_client` and this crate.
//!
//! On Windows a running executable cannot be deleted, and after a swap `bin/<executable>.old`
//! is this process's own: before it lets go of the lock it starts `cleanup --wait`, which
//! deletes that file once this process has exited (ADR-03-3), as `uninstall` does with `bin/`.
//!
//! The web app's update is started by the core, and the update stops that core: `--background`
//! starts `update --result-file <data folder>/update-result.json` so that it is not the core's
//! child (on Linux not in the core's user service either, which ends every process in it when
//! it stops) and returns once that process has written the file. Whoever knows last writes how
//! it ended: `update` itself (`running` first, then up to date, its own failures, and `done`
//! after a successful `install --update`), or the new version's `install --update` for its own
//! failures and refusals, which only it can tell. A process that dies in between leaves
//! `running` (or a half swap) behind; `--recover` puts that back and says so in the file, for a
//! core that starts later to read.

use std::cell::Cell;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use hub_client::release::{self, ReleaseError};
use hub_client::version::Version;

use crate::autostart::Ctx;
use crate::install::Recovered;
use crate::update_result::{self, Failed, Found, UpdateResult};
use crate::web::{self, ARCHIVE, remove_any, rename_retry};
use crate::{install, manage, paths, version};

const NOT_INSTALLED: &str = "Alweice Hub is not installed. Install it with the command in the \
                             README: https://github.com/always0537/alweice-hub#install";
const VERSION_MISSING: &str = "bin/VERSION is missing; run the install command again.";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";
const NOT_STARTED: &str = "The update did not start.";
const UNREADABLE: &str = "Unreadable update result.";

/// How long `--background` waits for the update it started to write the result file.
const BACKGROUND_WAIT: Duration = Duration::from_secs(10);
/// How often it looks.
const BACKGROUND_POLL: Duration = Duration::from_millis(100);

/// Where the new version is downloaded to: `<data folder>/update`.
fn update_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update")
}

/// Why step 5 or 6 failed: the step (`download`, `verify`, `install`) and the reason.
struct Failure {
    step: &'static str,
    reason: String,
    /// The release signature did not verify: the key hint follows.
    signature: bool,
}

impl Failure {
    fn new(step: &'static str, reason: String) -> Failure {
        Failure {
            step,
            reason,
            signature: false,
        }
    }

    fn io<'a>(step: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> Failure + 'a {
        move |e| Failure::new(step, format!("{}: {e}", path.display()))
    }
}

impl From<ReleaseError> for Failure {
    fn from(e: ReleaseError) -> Failure {
        let step = match e {
            ReleaseError::Signature(_)
            | ReleaseError::Sums(_)
            | ReleaseError::NotListed(_)
            | ReleaseError::Mismatch(_) => "verify",
            _ => "download",
        };
        Failure {
            step,
            signature: matches!(e, ReleaseError::Signature(_)),
            reason: e.to_string(),
        }
    }
}

/// What step 5 or 6 failing prints to stderr, line by line.
fn failure_lines(ctx: &Ctx, f: &Failure) -> Vec<String> {
    let mut lines = vec![format!(
        "Update failed at {}: {}. Log: {}",
        f.step,
        f.reason.trim_end_matches('.'),
        paths::log_file(&ctx.data_dir).display()
    )];
    if f.signature {
        lines.push(KEY_HINT.to_string());
    }
    lines
}

/// `--result-file`, when given: where this run writes how it is going and how it ended.
pub(crate) struct Record<'a> {
    path: Option<&'a Path>,
    /// A write failed already: said once, not again for each later write.
    warned: Cell<bool>,
}

impl<'a> Record<'a> {
    pub(crate) fn new(path: Option<&'a Path>) -> Record<'a> {
        Record {
            path,
            warned: Cell::new(false),
        }
    }

    /// Writes `result`; a file that cannot be written is said on stderr (once) and changes
    /// nothing else.
    pub(crate) fn write(&self, result: &UpdateResult) {
        if let Some(path) = self.path
            && let Err(e) = update_result::write(path, result)
            && !self.warned.replace(true)
        {
            eprintln!("Could not write {}: {e}", path.display());
        }
    }

    /// Prints `lines` to stderr and records them as a failure.
    pub(crate) fn fail(&self, lines: &[String], failed: impl FnOnce(String) -> Failed) -> ExitCode {
        for line in lines {
            eprintln!("{line}");
        }
        self.write(&UpdateResult::Failed(failed(lines.join("\n"))));
        ExitCode::FAILURE
    }

    /// A failure before any step: one line, no log.
    fn fail_plain(&self, line: impl Into<String>) -> ExitCode {
        self.fail(&[line.into()], Failed::plain)
    }

    /// Step 5 or 6 failed in this process: nothing was swapped.
    fn fail_step(&self, ctx: &Ctx, f: &Failure) -> ExitCode {
        self.fail(&failure_lines(ctx, f), |message| Failed {
            step: Some(f.step.to_string()),
            message,
            log: Some(log_text(ctx)),
            kept: None,
            rollback_failed: false,
        })
    }
}

/// `logs/core.log` as the result file has it.
pub(crate) fn log_text(ctx: &Ctx) -> String {
    paths::log_file(&ctx.data_dir).display().to_string()
}

/// What this process says it is in the result file: its pid and creation time.
fn running(ctx: &Ctx) -> UpdateResult {
    let pid = std::process::id();
    // This process exists, so the platform has its creation time; the clock is only a stand-in
    // that `same_process` still matches within its margin.
    let started_at = ctx.platform.process_started_at(pid).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    });
    UpdateResult::Running { pid, started_at }
}

const INSTALL_FAILED: &str = "The new version's install step failed.";

/// After `install --update <version>` ended with `code` (`None`: no exit code), with the result
/// file holding `current`: what to write, if anything. A failed `install` writes its own
/// failure, which says more than this process knows; only one that left `running` behind (it
/// ended before it could write) gets this process's.
fn after_install(code: Option<i32>, current: &Found, from: &str, to: &str) -> Option<UpdateResult> {
    if code == Some(0) {
        return Some(UpdateResult::Done {
            from: Some(from.to_string()),
            to: to.to_string(),
        });
    }
    match current {
        Found::Ended(_) => None,
        _ => Some(UpdateResult::Failed(Failed {
            step: Some("install".to_string()),
            ..Failed::plain(INSTALL_FAILED)
        })),
    }
}

/// Whether `a` and `b` are the same file: both resolve, to the same path.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Step 1: the installed executable is the one running; otherwise the line to print.
fn check_installed(ctx: &Ctx) -> Result<PathBuf, String> {
    let installed = paths::installed_exe(&ctx.data_dir);
    if !installed.is_file() {
        return Err(NOT_INSTALLED.to_string());
    }
    let me = std::env::current_exe();
    if !me.as_deref().is_ok_and(|me| same_file(me, &installed)) {
        return Err(format!(
            "Run the installed alweice-hub instead: {}",
            installed.display()
        ));
    }
    Ok(installed)
}

/// `update`; with `result_file`, also writes there that it runs and then how it ended.
pub fn run(ctx: &Ctx, result_file: Option<&Path>) -> ExitCode {
    let record = Record::new(result_file);
    // First of all: whoever waits for the file learns this process started, and which it is.
    record.write(&running(ctx));

    // 1. Only the installed executable: its built-in key is what releases are checked with.
    // Before the lock, which would make the data folder.
    if let Err(line) = check_installed(ctx) {
        return record.fail_plain(line);
    }

    // 2. Held until this function returns, through `install --update`.
    let _lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => return record.fail_plain(message),
    };

    // 3. Only a hint of which version to fetch; the signature decides what is trusted.
    let latest = match release::latest_version() {
        Ok(v) => v,
        Err(e) => {
            return record.fail_plain(format!(
                "Could not check for a new version: {}",
                e.to_string().trim_end_matches('.')
            ));
        }
    };

    // 4. Never to an older version, and nothing to do for the same one.
    let Some(current) = install::installed_version(&ctx.data_dir)
        .as_deref()
        .and_then(Version::parse)
    else {
        return record.fail_plain(VERSION_MISSING);
    };
    if latest <= current {
        if latest == current {
            println!("Alweice Hub {current} is up to date.");
        } else {
            println!(
                "Alweice Hub {current} is newer than the latest release {latest}; nothing to do."
            );
        }
        record.write(&UpdateResult::UpToDate {
            version: current.to_string(),
        });
        return ExitCode::SUCCESS;
    }

    // 5. and 6.
    let Some(asset) = hub_platform::release_asset_name() else {
        return record.fail_step(
            ctx,
            &Failure::new("download", "no release for this platform".to_string()),
        );
    };
    let dir = update_dir(&ctx.data_dir);
    let result = download_and_install(ctx, &latest, asset, &dir, result_file);
    // 7. One that cannot be removed now is removed by the next update's step 5.
    let _ = remove_any(&dir);
    if matches!(&result, Ok(Some(0))) {
        delete_old_after_exit(ctx);
    }
    // The lock goes when this function returns, after the cleanup process has started: it
    // waits for this process, then for the lock (ADR-03-6).
    match result {
        Ok(code) => {
            if let Some(path) = result_file
                && let Some(ended) = after_install(
                    code,
                    &update_result::read(path),
                    &current.to_string(),
                    &latest.to_string(),
                )
            {
                record.write(&ended);
            }
            code.and_then(|c| u8::try_from(c).ok())
                .map_or(ExitCode::FAILURE, ExitCode::from)
        }
        Err(f) => record.fail_step(ctx, &f),
    }
}

/// `update --background`: starts `update --result-file <data folder>/update-result.json` where
/// stopping the core does not end it, and prints the first thing it writes there. Checks what
/// `update` checks first, in the same order, without touching the result file.
pub fn background(ctx: &Ctx) -> ExitCode {
    let installed = match check_installed(ctx) {
        Ok(installed) => installed,
        Err(line) => {
            eprintln!("{line}");
            return ExitCode::FAILURE;
        }
    };
    // Only to say at once when another install runs: the update started below takes the lock
    // itself, so it is let go of first.
    match web::lock(ctx) {
        Ok(lock) => drop(lock),
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    }
    match start_in_background(ctx, &installed, BACKGROUND_WAIT) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Deletes the last result, starts `<installed> update --result-file <file>` outside the core's
/// service, and waits up to `wait` for that process to write the file: what it wrote, as one
/// line of JSON, or the message to print. This process never writes the file: the update says
/// `running` itself, since only it knows its pid, and a write here could land after its own.
fn start_in_background(ctx: &Ctx, installed: &Path, wait: Duration) -> Result<String, String> {
    let file = ctx.data_dir.join(update_result::FILE);
    remove_any(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let args: Vec<OsString> = vec![
        "update".into(),
        "--result-file".into(),
        file.clone().into_os_string(),
    ];
    ctx.platform
        .spawn_outside_service(installed, &args, &ctx.data_dir, &[], ctx.service_managed())
        .map_err(|e| e.to_string())?;
    // A process that started and then failed (systemd-run without a user manager) writes
    // nothing: the wait is what notices it.
    let deadline = Instant::now() + wait;
    loop {
        let shown = match update_result::read(&file) {
            Found::Missing => None,
            Found::Unreadable => Some(UpdateResult::Failed(Failed::plain(UNREADABLE))),
            Found::Running { pid, started_at } => Some(UpdateResult::Running { pid, started_at }),
            Found::Ended(ended) => Some(ended),
        };
        if let Some(result) = shown {
            return Ok(result.to_line());
        }
        if Instant::now() >= deadline {
            return Err(NOT_STARTED.to_string());
        }
        std::thread::sleep(BACKGROUND_POLL);
    }
}

/// How `--recover` ended, before it is written: `recover`'s outcome (`Err` when it failed),
/// `bin/VERSION` after it and `bin/VERSION.old` before it, and whether the result file already
/// holds how an update ended. What to write (if anything) and whether that is a success.
fn recovered_result(
    outcome: Result<Recovered, ()>,
    ended: bool,
    version: Option<&str>,
    old_version: Option<&str>,
) -> (Option<UpdateResult>, bool) {
    match outcome {
        // Only the leftovers of a finished swap: an update that ended and said so keeps its word.
        Ok(Recovered::Finished) if ended => (None, true),
        Ok(Recovered::Finished) => (
            Some(UpdateResult::Done {
                from: None,
                to: version.unwrap_or_default().to_string(),
            }),
            true,
        ),
        // Put back, or interrupted before anything was swapped: either way the version there now.
        Ok(Recovered::PutBack | Recovered::Nothing) => {
            let shown = version.unwrap_or("the previous version");
            let failed = Failed {
                kept: version.map(str::to_string),
                ..Failed::plain(format!("The update was interrupted; went back to {shown}."))
            };
            (Some(UpdateResult::Failed(failed)), true)
        }
        Err(()) => (
            Some(UpdateResult::Failed(Failed {
                rollback_failed: true,
                ..Failed::plain(repair_line(old_version))
            })),
            false,
        ),
    }
}

/// What to say when the old version could not be put back.
fn repair_line(old_version: Option<&str>) -> String {
    format!(
        "Could not go back to {}; run the install command again to repair.",
        old_version.unwrap_or("the previous version")
    )
}

/// `bin/VERSION.old`: the version a swap was moving away from.
fn old_version(data_dir: &Path) -> Option<String> {
    let file = install::old_of(&paths::bin_dir(data_dir).join("VERSION"));
    std::fs::read_to_string(file)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// `update --recover`: puts back an update that was cut off (its process ended while the result
/// file still says `running`, or a swap left `*.old` entries), and says in the result file what
/// happened. Nothing to do while another install or update holds the lock, nor while the update
/// the file names still runs.
pub fn recover(ctx: &Ctx) -> ExitCode {
    if let Err(line) = check_installed(ctx) {
        eprintln!("{line}");
        return ExitCode::FAILURE;
    }
    let _lock = match hub_client::install_lock::acquire(&ctx.data_dir) {
        Ok(lock) => lock,
        // Still at work.
        Err(hub_client::install_lock::LockError::Busy) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let file = ctx.data_dir.join(update_result::FILE);
    let found = update_result::read(&file);
    let interrupted = match found {
        // It writes `running` before it takes the lock, so a live one may not hold it yet.
        Found::Running { pid, started_at } => {
            if manage::same_process(ctx, pid, started_at) {
                return ExitCode::SUCCESS;
            }
            true
        }
        _ => false,
    };
    let data_dir = &ctx.data_dir;
    let leftovers = !install::olds(data_dir).is_empty();
    if !interrupted && !leftovers {
        return ExitCode::SUCCESS;
    }
    let old = old_version(data_dir);
    let outcome = put_back(ctx, leftovers).map_err(|()| {
        eprintln!("{}", repair_line(old.as_deref()));
    });
    let ended = matches!(found, Found::Ended(_));
    let (result, ok) = recovered_result(
        outcome,
        ended,
        install::installed_version(data_dir).as_deref(),
        old.as_deref(),
    );
    if let Some(result) = result {
        Record::new(Some(&file)).write(&result);
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `bin/<executable>.<pid>.recovering`: where `--recover` moves its own executable out of the
/// way. Not a `.old` name, so it is never taken for a swap's leftover.
fn moved_aside(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(format!(".{}.recovering", std::process::id()));
    PathBuf::from(name)
}

/// `install`'s `recover`. Where a running executable cannot be deleted (Windows) and the swap has
/// to be put back with the executable's `.old`, the `bin/` executable is this very process,
/// which `recover` would have to delete: it is renamed out of the way first (a running
/// executable can be renamed), and deleted by `cleanup --wait` once this process has exited.
/// Whenever `recover` leaves no executable in `bin/`, it is renamed back, so that something
/// there still runs.
fn put_back(ctx: &Ctx, leftovers: bool) -> Result<Recovered, ()> {
    let data_dir = &ctx.data_dir;
    let exe = paths::installed_exe(data_dir);
    // A finished swap only loses its `*.old` entries, and one cut off before the executable was
    // renamed keeps this executable where it is: neither deletes it.
    if !leftovers
        || ctx.platform.can_delete_running_exe()
        || std::fs::symlink_metadata(install::old_of(&exe)).is_err()
        || install::swap_finished(data_dir)
    {
        return install::recover(ctx).map_err(|_| ());
    }
    let aside = moved_aside(&exe);
    rename_retry(&exe, &aside).map_err(|e| {
        eprintln!("{}: {e}", exe.display());
    })?;
    let recovered = install::recover(ctx).map_err(|_| ());
    if std::fs::symlink_metadata(&exe).is_err() {
        let _ = rename_retry(&aside, &exe);
    } else {
        delete_after_exit(ctx, aside);
    }
    recovered
}

/// Step 7 where a running executable cannot be deleted (Windows): the swap renamed this very
/// process's executable to `bin/<executable>.old`, so a copy of it in the temporary folder runs
/// `cleanup --wait <this pid> <that file>`, which deletes it once this process has exited and
/// let go of the lock (as `uninstall` does). If that copy cannot start, the file stays until the
/// next install's `recover` removes it; the update has succeeded all the same.
fn delete_old_after_exit(ctx: &Ctx) {
    let old = install::old_of(&paths::installed_exe(&ctx.data_dir));
    if ctx.platform.can_delete_running_exe() || !old.exists() {
        return;
    }
    delete_after_exit(ctx, old);
}

/// Has a copy of this executable in the temporary folder delete `file` in `bin/` once this
/// process has exited and let go of the lock (`cleanup --wait`). Nothing happens when the copy
/// cannot start; the file stays.
fn delete_after_exit(ctx: &Ctx, file: PathBuf) {
    let p = ctx.platform;
    let Ok(copy) = p.copy_self_to_temp() else {
        return;
    };
    let args: Vec<OsString> = vec![
        "cleanup".into(),
        "--wait".into(),
        std::process::id().to_string().into(),
        file.into_os_string(),
    ];
    let cwd = copy
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let _ = p.spawn_detached(&copy, &args, &cwd, &[]);
}

/// Steps 5 and 6: downloads and checks `version` into `dir` (made anew), then runs the new
/// `install --update` and returns its exit code (`None` when it has none). `dir` is the
/// caller's to remove.
fn download_and_install(
    ctx: &Ctx,
    version: &Version,
    asset: &str,
    dir: &Path,
    result_file: Option<&Path>,
) -> Result<Option<i32>, Failure> {
    remove_any(dir).map_err(Failure::io("download", dir))?;
    std::fs::create_dir_all(dir).map_err(Failure::io("download", dir))?;

    let web = paths::installed_web_dir(&ctx.data_dir).exists();
    let mut required = vec![asset];
    if web {
        required.push(ARCHIVE);
    }
    // A test build's sidecar files travel with the new executable when the Release has them
    // (none in a release build).
    let optional: Vec<String> = version::sidecar_names(Path::new(asset))
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let optional: Vec<&str> = optional.iter().map(String::as_str).collect();
    release::download_verified(version, &required, &optional, dir)?;

    // Under the executable's own name: the new version reads only sidecars named after itself.
    let downloaded = dir.join(asset);
    let exe = paths::exe_in(dir);
    for (from, to) in version::sidecar_names(&downloaded)
        .into_iter()
        .zip(version::sidecar_names(&exe))
    {
        if from.is_file() {
            rename_retry(&from, &to).map_err(Failure::io("download", &from))?;
        }
    }
    rename_retry(&downloaded, &exe).map_err(Failure::io("download", &downloaded))?;
    hub_platform::make_executable(&exe).map_err(Failure::io("download", &exe))?;

    // 6. Only these options: they are all an older `update` and a newer `install` share.
    let mut cmd = Command::new(&exe);
    cmd.args(["install", "--update"]);
    if web {
        cmd.arg("--web-archive").arg(dir.join(ARCHIVE));
    }
    if let Some(path) = result_file {
        cmd.arg("--result-file").arg(path);
    }
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(Failure::io("install", &exe))?;
    Ok(status.code())
}

#[cfg(test)]
mod tests;
