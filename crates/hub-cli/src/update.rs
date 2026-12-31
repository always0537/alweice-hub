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
use crate::{install, manage, paths, terminal, version};

const NOT_INSTALLED: &str = "Alweice Hub is not installed. Install it with the command in the \
                             README: https://github.com/always0537/alweice-hub#install";
const VERSION_MISSING: &str = "bin/VERSION is missing; run the install command again.";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";
const NOT_STARTED: &str = "The update did not start.";
const UPDATING: &str = "Updating in the background. This terminal ends when Alweice Hub restarts.";

const BACKGROUND_WAIT: Duration = Duration::from_secs(10);
const BACKGROUND_POLL: Duration = Duration::from_millis(100);
const SETTLE_WAIT: Duration = Duration::from_secs(5);

fn update_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update")
}

struct Failure {
    step: &'static str,
    reason: String,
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

pub(crate) struct Record<'a> {
    path: Option<&'a Path>,
    warned: Cell<bool>,
}

impl<'a> Record<'a> {
    pub(crate) fn new(path: Option<&'a Path>) -> Record<'a> {
        Record {
            path,
            warned: Cell::new(false),
        }
    }

    pub(crate) fn write(&self, result: &UpdateResult) {
        if let Some(path) = self.path
            && let Err(e) = update_result::write(path, result)
            && !self.warned.replace(true)
        {
            eprintln!("Could not write {}: {e}", path.display());
        }
    }

    pub(crate) fn fail(&self, lines: &[String], failed: impl FnOnce(String) -> Failed) -> ExitCode {
        for line in lines {
            eprintln!("{line}");
        }
        self.write(&UpdateResult::Failed(failed(lines.join("\n"))));
        ExitCode::FAILURE
    }

    fn fail_plain(&self, line: impl Into<String>) -> ExitCode {
        self.fail(&[line.into()], Failed::plain)
    }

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

pub(crate) fn log_text(ctx: &Ctx) -> String {
    paths::log_file(&ctx.data_dir).display().to_string()
}

fn running(ctx: &Ctx) -> UpdateResult {
    let pid = std::process::id();
    let started_at = ctx.platform.process_started_at(pid).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    });
    UpdateResult::Running { pid, started_at }
}

const INSTALL_FAILED: &str = "The new version's install step failed.";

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

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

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

enum Release {
    UpToDate { version: Version },
    Newer { current: Version, latest: Version },
}

fn find_newer(ctx: &Ctx) -> Result<Release, String> {
    let latest = release::latest_version().map_err(|e| {
        format!(
            "Could not check for a new version: {}",
            e.to_string().trim_end_matches('.')
        )
    })?;
    let current = install::installed_version(&ctx.data_dir)
        .as_deref()
        .and_then(Version::parse)
        .ok_or(VERSION_MISSING)?;
    if latest > current {
        return Ok(Release::Newer { current, latest });
    }
    if latest == current {
        println!("Alweice Hub {current} is up to date.");
    } else {
        println!("Alweice Hub {current} is newer than the latest release {latest}; nothing to do.");
    }
    Ok(Release::UpToDate { version: current })
}

pub fn run(ctx: &Ctx, result_file: Option<&Path>) -> ExitCode {
    let record = Record::new(result_file);
    record.write(&running(ctx));

    if let Err(line) = check_installed(ctx) {
        return record.fail_plain(line);
    }

    let _lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => return record.fail_plain(message),
    };

    let (current, latest) = match find_newer(ctx) {
        Ok(Release::Newer { current, latest }) => (current, latest),
        Ok(Release::UpToDate { version }) => {
            record.write(&UpdateResult::UpToDate {
                version: version.to_string(),
            });
            return ExitCode::SUCCESS;
        }
        Err(line) => return record.fail_plain(line),
    };

    let Some(asset) = hub_platform::release_asset_name() else {
        return record.fail_step(
            ctx,
            &Failure::new("download", "no release for this platform".to_string()),
        );
    };
    let dir = update_dir(&ctx.data_dir);
    let result = download_and_install(ctx, &latest, asset, &dir, result_file);
    let _ = remove_any(&dir);
    if matches!(&result, Ok(Some(0))) {
        delete_old_after_exit(ctx);
    }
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

pub fn background(ctx: &Ctx) -> ExitCode {
    let installed = match check_installed(ctx) {
        Ok(installed) => installed,
        Err(line) => {
            eprintln!("{line}");
            return ExitCode::FAILURE;
        }
    };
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

/// systemd ends every process in the core's user service when it stops, so the update runs
/// outside it.
fn start_in_background(ctx: &Ctx, installed: &Path, wait: Duration) -> Result<String, String> {
    start_with(ctx, wait, |args| {
        ctx.platform.spawn_outside_service(
            installed,
            args,
            &ctx.data_dir,
            &[],
            ctx.service_managed(),
        )
    })
    .map(|first| first.to_line())
}

fn start_with(
    ctx: &Ctx,
    wait: Duration,
    spawn: impl FnOnce(&[OsString]) -> io::Result<u32>,
) -> Result<UpdateResult, String> {
    let file = ctx.data_dir.join(update_result::FILE);
    remove_any(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let args: Vec<OsString> = vec![
        "update".into(),
        "--result-file".into(),
        file.clone().into_os_string(),
    ];
    spawn(&args).map_err(|e| e.to_string())?;
    // systemd-run without a user manager starts, then fails and writes nothing.
    let deadline = Instant::now() + wait;
    loop {
        let shown = match update_result::read(&file) {
            Found::Missing => None,
            Found::Unreadable => Some(UpdateResult::Failed(Failed::plain(
                update_result::UNREADABLE,
            ))),
            Found::Running { pid, started_at } => Some(UpdateResult::Running { pid, started_at }),
            Found::Ended(ended) => Some(ended),
        };
        if let Some(result) = shown {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(NOT_STARTED.to_string());
        }
        std::thread::sleep(BACKGROUND_POLL);
    }
}

pub fn run_in_terminal(ctx: &Ctx, hub: u32) -> ExitCode {
    let ended = start_from_terminal(ctx, hub).and_then(|started| {
        let Some(started) = started else {
            return Ok(());
        };
        println!("{UPDATING}");
        wait_for_end(ctx, &started, SETTLE_WAIT)
    });
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

struct Started {
    first: UpdateResult,
    to: Version,
}

fn start_from_terminal(ctx: &Ctx, hub: u32) -> Result<Option<Started>, String> {
    let installed = check_installed(ctx)?;
    let lock = web::lock(ctx)?;
    let Release::Newer { latest, .. } = find_newer(ctx)? else {
        return Ok(None);
    };
    drop(lock);
    let first = start_with(ctx, BACKGROUND_WAIT, |args| {
        terminal::spawn_outside(ctx, hub, &installed, args)
    })?;
    Ok(Some(Started { first, to: latest }))
}

fn still_runs(ctx: &Ctx, seen: &UpdateResult) -> bool {
    match seen {
        UpdateResult::Running { pid, started_at } => manage::same_process(ctx, *pid, *started_at),
        _ => false,
    }
}

fn is_installed(ctx: &Ctx, version: &Version) -> bool {
    install::installed_version(&ctx.data_dir)
        .as_deref()
        .and_then(Version::parse)
        .as_ref()
        == Some(version)
}

fn wait_for_end(ctx: &Ctx, started: &Started, settle: Duration) -> Result<(), String> {
    let file = ctx.data_dir.join(update_result::FILE);
    loop {
        let result = update_result::judge(
            || read_settled(&file, settle),
            |pid, started_at| manage::same_process(ctx, pid, started_at),
        );
        match result {
            Some(UpdateResult::Running { .. }) => std::thread::sleep(BACKGROUND_POLL),
            Some(UpdateResult::Done { .. } | UpdateResult::UpToDate { .. }) => return Ok(()),
            Some(UpdateResult::Failed(failed)) => return Err(failed.message),
            None if !still_runs(ctx, &started.first) && is_installed(ctx, &started.to) => {
                return Ok(());
            }
            None => return Err(update_result::ENDED_WITHOUT_RESULT.to_string()),
        }
    }
}

fn read_settled(file: &Path, wait: Duration) -> Found {
    let deadline = Instant::now() + wait;
    loop {
        match update_result::read(file) {
            Found::Missing | Found::Unreadable if Instant::now() < deadline => {
                std::thread::sleep(BACKGROUND_POLL);
            }
            found => return found,
        }
    }
}

fn recovered_result(
    outcome: Result<Recovered, ()>,
    ended: bool,
    version: Option<&str>,
    old_version: Option<&str>,
) -> (Option<UpdateResult>, bool) {
    match outcome {
        Ok(Recovered::Finished) if ended => (None, true),
        Ok(Recovered::Finished) => (
            Some(UpdateResult::Done {
                from: None,
                to: version.unwrap_or_default().to_string(),
            }),
            true,
        ),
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

fn repair_line(old_version: Option<&str>) -> String {
    format!(
        "Could not go back to {}; run the install command again to repair.",
        old_version.unwrap_or("the previous version")
    )
}

fn old_version(data_dir: &Path) -> Option<String> {
    let file = install::old_of(&paths::bin_dir(data_dir).join("VERSION"));
    std::fs::read_to_string(file)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn recover(ctx: &Ctx) -> ExitCode {
    if let Err(line) = check_installed(ctx) {
        eprintln!("{line}");
        return ExitCode::FAILURE;
    }
    let _lock = match hub_client::install_lock::acquire(&ctx.data_dir) {
        Ok(lock) => lock,
        Err(hub_client::install_lock::LockError::Busy) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let file = ctx.data_dir.join(update_result::FILE);
    let found = update_result::read(&file);
    let interrupted = match found {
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

fn moved_aside(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(format!(".{}.recovering", std::process::id()));
    PathBuf::from(name)
}

/// Windows cannot delete a running executable, but can rename it.
fn put_back(ctx: &Ctx, leftovers: bool) -> Result<Recovered, ()> {
    let data_dir = &ctx.data_dir;
    let exe = paths::installed_exe(data_dir);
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

fn delete_old_after_exit(ctx: &Ctx) {
    let old = install::old_of(&paths::installed_exe(&ctx.data_dir));
    if ctx.platform.can_delete_running_exe() || !old.exists() {
        return;
    }
    delete_after_exit(ctx, old);
}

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
    let optional: Vec<String> = version::sidecar_names(Path::new(asset))
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let optional: Vec<&str> = optional.iter().map(String::as_str).collect();
    release::download_verified(version, &required, &optional, dir)?;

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

    // An older `update` and a newer `install` share only these options.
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
