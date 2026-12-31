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
use crate::terminal::{self, Around, Outside};
use crate::update_result::{self, By, Failed, Found, UpdateResult};
use crate::web::{self, ARCHIVE, remove_any, rename_retry};
use crate::{install, manage, paths, version};

const NOT_INSTALLED: &str = "Alweice Hub is not installed. Install it with the command in the \
                             README: https://github.com/always0537/alweice-hub#install";
const VERSION_MISSING: &str = "bin/VERSION is missing; run the install command again.";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";
const NOT_STARTED: &str = "The update did not start.";

const BACKGROUND_WAIT: Duration = Duration::from_secs(10);
const BACKGROUND_POLL: Duration = Duration::from_millis(100);
const SETTLE_WAIT: Duration = Duration::from_secs(5);

fn update_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update")
}

pub fn ready_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update-ready")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Whole,
    Prepare,
    Install(Version),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Order {
    pub step: Step,
    pub by: By,
}

impl Order {
    pub fn args(self) -> Vec<OsString> {
        let mut args: Vec<OsString> = match self.step {
            Step::Whole => Vec::new(),
            Step::Prepare => vec!["--prepare".into()],
            Step::Install(version) => vec!["--prepared".into(), version.to_string().into()],
        };
        if let Some(by) = self.by.word() {
            args.extend(["--by".into(), by.into()]);
        }
        args
    }
}

pub fn parse_version(text: &str) -> Result<Version, String> {
    Version::parse(text).ok_or_else(|| "expected <major>.<minor>.<patch>".to_string())
}

type Download<'a> = &'a dyn Fn(&Version, &[&str], &[&str], &Path) -> Result<(), ReleaseError>;

struct Releases<'a> {
    latest: &'a dyn Fn() -> Result<Version, ReleaseError>,
    download: Download<'a>,
}

const PUBLISHED: Releases = Releases {
    latest: &release::latest_version,
    download: &release::download_verified,
};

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
    by: By,
    warned: Cell<bool>,
}

impl<'a> Record<'a> {
    fn new(path: Option<&'a Path>, by: By) -> Record<'a> {
        Record {
            path,
            by,
            warned: Cell::new(false),
        }
    }

    pub(crate) fn that_goes_on(path: Option<&'a Path>) -> Record<'a> {
        let by = path.map(|path| update_result::read_with_by(path).0);
        Record::new(path, by.unwrap_or_default())
    }

    pub(crate) fn write(&self, result: &UpdateResult) {
        if let Some(warning) = self.write_or_warning(result) {
            eprintln!("{warning}");
        }
    }

    fn write_or_warning(&self, result: &UpdateResult) -> Option<String> {
        let path = self.path?;
        let e = update_result::write(path, self.by, result).err()?;
        let is_first = !self.warned.replace(true);
        is_first.then(|| format!("Could not write {}: {e}", path.display()))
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

fn running(ctx: &Ctx, preparing: bool) -> UpdateResult {
    let pid = std::process::id();
    let started_at = ctx.platform.process_started_at(pid).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    });
    UpdateResult::Running {
        pid,
        started_at,
        preparing,
    }
}

const INSTALL_FAILED: &str = "The new version's install step failed.";

fn after_install(code: Option<i32>, current: &Found, from: &str, to: &str) -> Option<UpdateResult> {
    if code == Some(0) {
        return Some(UpdateResult::Done {
            from: Some(from.to_string()),
            to: to.to_string(),
        });
    }
    if current.tells_how_an_install_ended() {
        return None;
    }
    Some(UpdateResult::Failed(Failed {
        step: Some("install".to_string()),
        ..Failed::plain(INSTALL_FAILED)
    }))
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

fn current_version(ctx: &Ctx) -> Result<Version, String> {
    let installed = install::installed_version(&ctx.data_dir);
    let version = installed.as_deref().and_then(Version::parse);
    version.ok_or_else(|| VERSION_MISSING.to_string())
}

fn nothing_newer(current: &Version, latest: &Version) -> String {
    if latest == current {
        format!("Alweice Hub {current} is up to date.")
    } else {
        format!("Alweice Hub {current} is newer than the latest release {latest}; nothing to do.")
    }
}

fn find_newer(ctx: &Ctx, releases: &Releases) -> Result<Release, String> {
    let latest = (releases.latest)().map_err(|e| {
        format!(
            "Could not check for a new version: {}",
            e.to_string().trim_end_matches('.')
        )
    })?;
    let current = current_version(ctx)?;
    if latest > current {
        return Ok(Release::Newer { current, latest });
    }
    println!("{}", nothing_newer(&current, &latest));
    Ok(Release::UpToDate { version: current })
}

pub fn run(ctx: &Ctx, result_file: Option<&Path>, order: Order) -> ExitCode {
    run_with(ctx, result_file, order, &PUBLISHED, check_installed)
}

fn run_with(
    ctx: &Ctx,
    result_file: Option<&Path>,
    order: Order,
    releases: &Releases,
    check: impl FnOnce(&Ctx) -> Result<PathBuf, String>,
) -> ExitCode {
    let record = Record::new(result_file, order.by);
    record.write(&running(ctx, order.step == Step::Prepare));
    if let Err(line) = check(ctx) {
        return record.fail_plain(line);
    }
    match order.step {
        Step::Whole => update(ctx, &record, releases),
        Step::Prepare => prepare(ctx, &record, releases),
        Step::Install(version) => install_prepared(ctx, &record, version),
    }
}

fn update(ctx: &Ctx, record: &Record, releases: &Releases) -> ExitCode {
    let _lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => return record.fail_plain(message),
    };
    let (current, latest) = match find_newer(ctx, releases) {
        Ok(Release::Newer { current, latest }) => (current, latest),
        Ok(Release::UpToDate { version }) => return up_to_date(record, version),
        Err(line) => return record.fail_plain(line),
    };
    let dir = update_dir(&ctx.data_dir);
    let installed = Wanted::now(ctx, "download").and_then(|wanted| {
        download(&wanted, &latest, &dir, releases)?;
        install_from(&wanted, &dir, record.path)
    });
    finish(ctx, record, &dir, installed, current, latest)
}

fn prepare(ctx: &Ctx, record: &Record, releases: &Releases) -> ExitCode {
    let lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => return record.fail_plain(message),
    };
    let dir = ready_dir(&ctx.data_dir);
    if let Err(e) = remove_any(&dir) {
        return record.fail_step(ctx, &Failure::io("download", &dir)(e));
    }
    let latest = match find_newer(ctx, releases) {
        Ok(Release::Newer { latest, .. }) => latest,
        Ok(Release::UpToDate { version }) => return up_to_date(record, version),
        Err(line) => return record.fail_plain(line),
    };
    let downloaded =
        Wanted::now(ctx, "download").and_then(|wanted| download(&wanted, &latest, &dir, releases));
    if let Err(f) = downloaded {
        let _ = remove_any(&dir);
        return record.fail_step(ctx, &f);
    }
    drop(lock);
    record.write(&UpdateResult::Ready {
        to: latest.to_string(),
    });
    ExitCode::SUCCESS
}

fn install_prepared(ctx: &Ctx, record: &Record, version: Version) -> ExitCode {
    let _lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => return record.fail_plain(message),
    };
    let dir = ready_dir(&ctx.data_dir);
    let current = match current_version(ctx) {
        Ok(current) => current,
        Err(line) => {
            let _ = remove_any(&dir);
            return record.fail_plain(line);
        }
    };
    let installed = Wanted::now(ctx, "verify").and_then(|wanted| {
        verify_again(&wanted, &version, &dir, release::update_public_key())?;
        install_from(&wanted, &dir, record.path)
    });
    finish(ctx, record, &dir, installed, current, version)
}

fn up_to_date(record: &Record, version: Version) -> ExitCode {
    record.write(&UpdateResult::UpToDate {
        version: version.to_string(),
    });
    ExitCode::SUCCESS
}

fn finish(
    ctx: &Ctx,
    record: &Record,
    dir: &Path,
    installed: Result<Option<i32>, Failure>,
    current: Version,
    new: Version,
) -> ExitCode {
    let _ = remove_any(dir);
    if matches!(&installed, Ok(Some(0))) {
        delete_old_after_exit(ctx);
    }
    match installed {
        Ok(code) => {
            if let Some(path) = record.path
                && let Some(ended) = after_install(
                    code,
                    &update_result::read(path),
                    &current.to_string(),
                    &new.to_string(),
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

pub fn background(ctx: &Ctx, order: Order) -> ExitCode {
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
    match start_in_background(ctx, &installed, order, BACKGROUND_WAIT) {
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
fn start_in_background(
    ctx: &Ctx,
    installed: &Path,
    order: Order,
    wait: Duration,
) -> Result<String, String> {
    start_with(ctx, order, wait, |args| {
        ctx.platform.spawn_outside_service(
            installed,
            args,
            &ctx.data_dir,
            &[],
            ctx.service_managed(),
        )
    })
    .map(|first| first.to_line(order.by))
}

fn start_with(
    ctx: &Ctx,
    order: Order,
    wait: Duration,
    spawn: impl FnOnce(&[OsString]) -> io::Result<u32>,
) -> Result<UpdateResult, String> {
    let file = ctx.data_dir.join(update_result::FILE);
    remove_any(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut args: Vec<OsString> = vec![
        "update".into(),
        "--result-file".into(),
        file.clone().into_os_string(),
    ];
    args.extend(order.args());
    spawn(&args).map_err(|e| e.to_string())?;
    // systemd-run without a user manager starts, then fails and writes nothing.
    let deadline = Instant::now() + wait;
    loop {
        let shown = match update_result::read(&file) {
            Found::Missing => None,
            Found::Unreadable => Some(UpdateResult::Failed(Failed::plain(
                update_result::UNREADABLE,
            ))),
            Found::Running {
                pid,
                started_at,
                preparing,
            } => Some(UpdateResult::Running {
                pid,
                started_at,
                preparing,
            }),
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

pub fn run_outside(ctx: &Ctx, around: Around) -> ExitCode {
    let started = check_installed(ctx)
        .and_then(|installed| start_outside(ctx, around.hub, &installed, &PUBLISHED));
    let ended = started.and_then(|started| {
        let Some(started) = started else {
            return Ok(());
        };
        println!("{}", Outside::Update.notice(around.place));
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

fn start_outside(
    ctx: &Ctx,
    hub: u32,
    installed: &Path,
    releases: &Releases,
) -> Result<Option<Started>, String> {
    let lock = web::lock(ctx)?;
    let Release::Newer { latest, .. } = find_newer(ctx, releases)? else {
        return Ok(None);
    };
    drop(lock);
    let first = start_with(ctx, Order::default(), BACKGROUND_WAIT, |args| {
        terminal::spawn_outside(ctx, hub, installed, args)
    })?;
    Ok(Some(Started { first, to: latest }))
}

fn still_runs(ctx: &Ctx, seen: &UpdateResult) -> bool {
    match seen {
        UpdateResult::Running {
            pid, started_at, ..
        } => manage::same_process(ctx, *pid, *started_at),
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
            Some(UpdateResult::Ready { .. }) | None => {
                return Err(update_result::ENDED_WITHOUT_RESULT.to_string());
            }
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
    recover_installed(ctx)
}

fn recover_installed(ctx: &Ctx) -> ExitCode {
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
        Found::Running {
            pid, started_at, ..
        } => {
            if manage::same_process(ctx, pid, started_at) {
                return ExitCode::SUCCESS;
            }
            if found.is_preparing() {
                return clear_download(ctx, &file);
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
        install::leave_the_sessions_ended(data_dir);
    });
    let ended = found.tells_how_an_install_ended();
    let (result, ok) = recovered_result(
        outcome,
        ended,
        install::installed_version(data_dir).as_deref(),
        old.as_deref(),
    );
    if let Some(result) = result {
        Record::that_goes_on(Some(&file)).write(&result);
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn clear_download(ctx: &Ctx, result_file: &Path) -> ExitCode {
    let dir = ready_dir(&ctx.data_dir);
    for left in [&dir, result_file] {
        if let Err(e) = remove_any(left) {
            eprintln!("{}: {e}", left.display());
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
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

struct Wanted {
    asset: &'static str,
    web: bool,
}

impl Wanted {
    fn now(ctx: &Ctx, step: &'static str) -> Result<Wanted, Failure> {
        let asset = hub_platform::release_asset_name()
            .ok_or_else(|| Failure::new(step, "no release for this platform".to_string()))?;
        let web = paths::installed_web_dir(&ctx.data_dir).exists();
        Ok(Wanted { asset, web })
    }

    fn names(&self) -> Vec<&'static str> {
        let mut names = vec![self.asset];
        names.extend(self.web.then_some(ARCHIVE));
        names
    }
}

fn download(
    wanted: &Wanted,
    version: &Version,
    dir: &Path,
    releases: &Releases,
) -> Result<(), Failure> {
    remove_any(dir).map_err(Failure::io("download", dir))?;
    std::fs::create_dir_all(dir).map_err(Failure::io("download", dir))?;
    let optional: Vec<String> = version::sidecar_names(Path::new(wanted.asset))
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let optional: Vec<&str> = optional.iter().map(String::as_str).collect();
    (releases.download)(version, &wanted.names(), &optional, dir)?;
    Ok(())
}

fn verify_again(
    wanted: &Wanted,
    version: &Version,
    dir: &Path,
    key: Option<[u8; 32]>,
) -> Result<(), Failure> {
    release::verify_folder(dir, key, version, &wanted.names()).map_err(|e| Failure {
        step: "verify",
        ..Failure::from(e)
    })
}

fn install_from(
    wanted: &Wanted,
    dir: &Path,
    result_file: Option<&Path>,
) -> Result<Option<i32>, Failure> {
    let downloaded = dir.join(wanted.asset);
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
    if wanted.web {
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
