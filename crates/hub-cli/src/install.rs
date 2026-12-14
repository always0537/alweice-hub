//! `alweice-hub install` (hidden): the install scripts run it to install or update, and
//! `alweice-hub update` runs the new version's `install --update`. It puts the running
//! executable into `<data folder>/bin/`, adds `bin` to the user's PATH, registers login start,
//! then starts the core and checks that the core answering is this version (in `--update` mode
//! only when the core was running before; otherwise it runs `bin/alweice-hub --version` once).
//!
//! Run again over an install, it brings it to this version when this version is newer (stop the
//! core, back up `hub.db`, rename the installed set to `*.old`, put the new files in, write
//! `bin/VERSION` last, start), refuses when the installed version is newer, and fills in what is
//! missing (PATH, login start as the setting says, and the core running, except in `--update`
//! mode when it was not running before). The settings are written only by a fresh install. A
//! failure undoes what this run did: a fresh install leaves no `bin/`, PATH entry or login start
//! item; an update puts the old set and `hub.db` back and starts the old core again if it was
//! running. When that fails too, it says so and asks for the install command to be run again.
//!
//! `--update` is for `alweice-hub update` only. It does not take the install lock: the `update`
//! that runs it holds the lock from start to end. The web app comes from `--web-archive`, never
//! downloaded; with `--result-file` a failure or a refusal is also written to that file (a
//! success is `update`'s to write). An older `update` runs a newer `install`, so these arguments
//! may be added to but never renamed or given another meaning.
//!
//! One of the two places the CLI changes the data folder itself (with `uninstall.rs`): there is
//! no core to ask while installing. Of the core it uses only `hub_core::config`; `hub.db` is
//! copied and renamed as files, never opened.
//!
//! Written here so nobody reads it as an oversight: no signature check here (only `SHA256SUMS`;
//! `alweice-hub update` checks the signature before it runs this) and no way to install a chosen
//! or an older version.

use std::fs;
use std::io::{self, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use hub_client::install_lock::{self, LockError};
use hub_client::version::Version;
use hub_core::config::{self as core_config, Config, Key};

use crate::autostart::{self, Ctx, Mechanism};
use crate::manage::{self, StartError, Started, StopResult};
use crate::update::{Record, log_text};
use crate::update_result::Failed;
use crate::web::{self, remove_any, rename_retry};
use crate::{config, paths, version};

/// How long the new core has to report this version.
const VERIFY_WAIT: Duration = Duration::from_secs(30);
/// How long `<exe> --version` has to answer.
const VERSION_WAIT: Duration = Duration::from_secs(10);
const VERSION_FILE: &str = "VERSION";
const OLD: &str = ".old";

/// How many ports `--port auto` tries, from the first.
const AUTO_PORTS: u16 = 100;

/// `install --port`: a port, or `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortArg {
    Number(u16),
    Auto,
}

/// `--port`'s value: `auto`, or a port from 1 to 65535.
pub fn parse_port(value: &str) -> Result<PortArg, String> {
    if value == "auto" {
        return Ok(PortArg::Auto);
    }
    match value.parse::<u16>() {
        Ok(0) | Err(_) => Err("expected a port from 1 to 65535, or auto".to_string()),
        Ok(port) => Ok(PortArg::Number(port)),
    }
}

/// The first of `count` ports from `first` that `free` says yes to; the last of them when none
/// is, so that starting the core reports that port in use. The range ends at 65535.
fn pick_port(first: u16, count: u16, free: impl Fn(u16) -> bool) -> u16 {
    let mut last = first;
    for port in (0..count.max(1)).map_while(|i| first.checked_add(i)) {
        if free(port) {
            return port;
        }
        last = port;
    }
    last
}

/// Free right now? Only tried and let go, as `start_core` does; the core binds it again. Never
/// held: nothing is kept open while the install goes on.
fn port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Where `--port auto` starts and how many ports it tries.
#[cfg(feature = "test-hooks")]
fn auto_ports() -> (u16, u16) {
    let read = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u16>().ok());
    (
        read("HUB_TEST_AUTO_PORT_FIRST").unwrap_or(core_config::DEFAULT_PORT),
        read("HUB_TEST_AUTO_PORT_COUNT").unwrap_or(AUTO_PORTS),
    )
}

#[cfg(not(feature = "test-hooks"))]
fn auto_ports() -> (u16, u16) {
    (core_config::DEFAULT_PORT, AUTO_PORTS)
}

/// A step that failed: its name (`platform`, `lock`, `recover`, `config`, `stop`, `backup`, `copy`,
/// `web`, `path`, `autostart`, `start`, `verify`) and why.
#[derive(Debug)]
pub struct Failure {
    pub step: &'static str,
    pub reason: String,
}

/// Why the steps ended early: a step failed (and what this run did is undone), or the install
/// was refused before anything was changed (the message is all there is to say).
#[derive(Debug)]
enum Stopped {
    Failed(Failure),
    Refused(String),
}

impl From<Failure> for Stopped {
    fn from(f: Failure) -> Self {
        Stopped::Failed(f)
    }
}

/// The refusal when `installed` is newer than `mine`; `None` when it is not, or when either
/// does not read as a version (then the install goes on as before).
fn newer_installed(installed: &str, mine: &str) -> Option<String> {
    let newer = Version::parse(installed)? > Version::parse(mine)?;
    newer.then(|| {
        format!(
            "Alweice Hub {installed} is installed, which is newer than {mine}. To install an \
             older version, run alweice-hub uninstall --purge first."
        )
    })
}

fn failure(step: &'static str, reason: impl Into<String>) -> Failure {
    Failure {
        step,
        reason: reason.into(),
    }
}

fn io_failure<'a>(step: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> Failure + 'a {
    move |e| failure(step, format!("{}: {e}", path.display()))
}

/// `bin/VERSION`; `None` when missing or empty.
pub fn installed_version(data_dir: &Path) -> Option<String> {
    fs::read_to_string(paths::bin_dir(data_dir).join(VERSION_FILE))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

// The database files, in the data folder. Written out here rather than taken from the core's
// store module: of the core this file uses only `hub_core::config`.
const DB: &str = "hub.db";
const DB_WAL: &str = "hub.db-wal";
const DB_SHM: &str = "hub.db-shm";
/// The backups a swap makes, and the marker for "there was no database before this swap".
const DB_BAK: &str = "hub.db.bak";
const DB_WAL_BAK: &str = "hub.db-wal.bak";
const DB_NONE: &str = "hub.db.bak-none";
/// What a backup is called while it is being written.
const PART: &str = ".part";

/// `<path>.part`.
fn part_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(PART);
    PathBuf::from(name)
}

/// Whether anything (a file, a folder, a link) is at `path`. Not `is_file`: something there that
/// is not a plain file has to make the backup fail, not be skipped.
fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Every backup file a swap can leave: the three and each with `.part`.
fn db_backups(data_dir: &Path) -> Vec<PathBuf> {
    [DB_BAK, DB_WAL_BAK, DB_NONE]
        .iter()
        .flat_map(|name| {
            let file = data_dir.join(name);
            [part_of(&file), file]
        })
        .collect()
}

/// Deletes every backup file; the first that cannot be deleted, with its error.
fn delete_db_backups(data_dir: &Path) -> Result<(), (PathBuf, io::Error)> {
    let mut first_error = None;
    for file in db_backups(data_dir) {
        if let Err(e) = remove_any(&file) {
            first_error.get_or_insert((file, e));
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Backs up `hub.db` (and `hub.db-wal` when there is one) as `hub.db.bak` (`hub.db-wal.bak`),
/// or, without a database, writes the empty marker `hub.db.bak-none`; each written as `.part`
/// first and renamed when all are written. The core is stopped, so the files do not change
/// meanwhile. On failure no backup file is left; the error names the file copied from, or,
/// where there is none, the file written, renamed or deleted.
fn backup_db(data_dir: &Path) -> Result<(), (PathBuf, io::Error)> {
    let result = (|| {
        delete_db_backups(data_dir)?;
        let db = data_dir.join(DB);
        let mut done = Vec::new();
        if there(&db) {
            let wal = data_dir.join(DB_WAL);
            let mut copies = vec![(db, data_dir.join(DB_BAK))];
            if there(&wal) {
                copies.push((wal, data_dir.join(DB_WAL_BAK)));
            }
            for (from, to) in copies {
                fs::copy(&from, part_of(&to)).map_err(|e| (from, e))?;
                done.push(to);
            }
        } else {
            let marker = data_dir.join(DB_NONE);
            let part = part_of(&marker);
            fs::write(&part, "").map_err(|e| (part, e))?;
            done.push(marker);
        }
        for file in done {
            let part = part_of(&file);
            rename_retry(&part, &file).map_err(|e| (part, e))?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = delete_db_backups(data_dir);
    }
    result
}

/// Puts the database back as it was before the swap the backups are from: from `hub.db.bak`
/// (and `hub.db-wal.bak`), or, with the marker `hub.db.bak-none`, by deleting the database the
/// new version made. Without either, the database is left alone (an install from before
/// backups existed may have been interrupted; its database is the user's).
fn restore_db(data_dir: &Path) -> io::Result<()> {
    let db = data_dir.join(DB);
    let wal = data_dir.join(DB_WAL);
    let bak = data_dir.join(DB_BAK);
    let wal_bak = data_dir.join(DB_WAL_BAK);
    let none = data_dir.join(DB_NONE);
    if !there(&bak) && !there(&none) {
        return Ok(());
    }
    for file in [&db, &wal, &data_dir.join(DB_SHM)] {
        remove_any(file)?;
    }
    if there(&bak) {
        rename_retry(&bak, &db)?;
        if there(&wal_bak) {
            rename_retry(&wal_bak, &wal)?;
        }
        Ok(())
    } else {
        remove_any(&none)
    }
}

/// `<path>.old`.
pub(crate) fn old_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(OLD);
    PathBuf::from(name)
}

/// What one install consists of in `bin/`, in the order a swap renames them to `*.old`: the
/// web app, `VERSION`, the test sidecars, and the executable last. So `<executable>.old`
/// existing means every member that was there has been renamed (and anything without a `.old`
/// is the new version's).
fn set_members(data_dir: &Path) -> Vec<PathBuf> {
    let exe = paths::installed_exe(data_dir);
    let mut set = vec![
        paths::installed_web_dir(data_dir),
        paths::bin_dir(data_dir).join(VERSION_FILE),
    ];
    set.extend(version::sidecar_names(&exe));
    set.push(exe);
    set
}

/// The members of the set that have a `*.old` (other `*.old` names in `bin/` are not this
/// set's).
pub(crate) fn olds(data_dir: &Path) -> Vec<PathBuf> {
    set_members(data_dir)
        .into_iter()
        .filter(|m| fs::symlink_metadata(old_of(m)).is_ok())
        .collect()
}

/// What `<exe> --version` says, without the program name (its last word).
///
/// The one place the `--version` output is read: everywhere else the installed version is
/// `bin/VERSION` (SPEC D7). Recovering an interrupted swap (step 3) needs what the executable
/// itself is, to tell whether `bin/VERSION` belongs to it; `--update` with the core stopped
/// checks the new executable with it. `None` when it cannot run, fails, or has not ended within
/// `VERSION_WAIT` (then it is killed).
fn exe_version(exe: &Path) -> Option<String> {
    let mut child = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + VERSION_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    // Read once it has ended: the output is one line, it cannot fill the pipe.
    let mut out = Vec::new();
    child.stdout.take()?.read_to_end(&mut out).ok()?;
    let text = String::from_utf8_lossy(&out);
    let v = text.trim().rsplit(' ').next()?.to_string();
    (status.success() && !v.is_empty()).then_some(v)
}

/// `--update` with the core stopped: whether `exe --version` (`reported`; `None` when it did not
/// answer) is this version.
fn check_reported(exe: &Path, reported: Option<&str>, mine: &str) -> Result<(), Failure> {
    match reported {
        Some(v) if v == mine => Ok(()),
        Some(v) => Err(failure(
            "verify",
            format!("{} --version reports {v}, not {mine}", exe.display()),
        )),
        None => Err(failure(
            "verify",
            format!("{} --version did not answer", exe.display()),
        )),
    }
}

/// Puts the old set back. Once the executable had been renamed (the whole set was), members
/// without a `.old` are the new version's and go; before that, nothing new was put in, and only
/// the renamed members are renamed back. The executable first; every member is tried, and the
/// first error is returned.
fn restore_olds(data_dir: &Path) -> io::Result<()> {
    let exe = paths::installed_exe(data_dir);
    let renamed_all = fs::symlink_metadata(old_of(&exe)).is_ok();
    let mut members = set_members(data_dir);
    members.reverse();
    let mut first_error = None;
    for member in members {
        let old = old_of(&member);
        let result = if fs::symlink_metadata(&old).is_ok() {
            remove_any(&member).and_then(|()| rename_retry(&old, &member))
        } else if renamed_all {
            remove_any(&member)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Done with the set's `*.old` entries: deleted where the member is there, renamed back where it
/// is missing (a rollback that could not finish), so no member's only copy is deleted. A test
/// sidecar goes with the executable: while the executable is there, a sidecar it lacks is one the
/// new version does not have, and its `*.old` is deleted too. One that cannot be deleted or
/// renamed stays.
fn delete_olds(data_dir: &Path) {
    let exe = paths::installed_exe(data_dir);
    let exe_there = fs::symlink_metadata(&exe).is_ok();
    let sidecars = version::sidecar_names(&exe);
    for member in olds(data_dir) {
        let old = old_of(&member);
        let goes = exe_there && sidecars.contains(&member);
        let _ = if goes || fs::symlink_metadata(&member).is_ok() {
            remove_any(&old)
        } else {
            rename_retry(&old, &member)
        };
    }
}

/// What `recover` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recovered {
    /// No swap left unfinished.
    Nothing,
    /// The swap had finished; only its leftovers were deleted.
    Finished,
    /// The swap had not finished: the old set was put back.
    PutBack,
}

/// Whether the swap that left `*.old` entries had finished: `bin/VERSION` is what the installed
/// executable says it is.
pub(crate) fn swap_finished(data_dir: &Path) -> bool {
    let exe = paths::installed_exe(data_dir);
    match installed_version(data_dir) {
        Some(v) => exe.is_file() && exe_version(&exe).as_deref() == Some(v.as_str()),
        None => false,
    }
}

/// A swap a previous run did not finish is put back, `hub.db` included as far as its backup
/// says, or, when it did finish, its leftovers are deleted. Backups left without a swap to put
/// back are deleted too.
pub(crate) fn recover(ctx: &Ctx) -> Result<Recovered, Failure> {
    let data_dir = &ctx.data_dir;
    if olds(data_dir).is_empty() {
        let _ = delete_db_backups(data_dir);
        return Ok(Recovered::Nothing);
    }
    if swap_finished(data_dir) {
        delete_olds(data_dir);
        let _ = delete_db_backups(data_dir);
        return Ok(Recovered::Finished);
    }
    stop(ctx, "recover")?;
    // Without a backup or the marker the database stays as it is: the interrupted swap may
    // be from a version that made no backups.
    restore_db(data_dir).map_err(|e| failure("recover", e.to_string()))?;
    restore_olds(data_dir).map_err(|e| failure("recover", e.to_string()))?;
    Ok(Recovered::PutBack)
}

/// Stops the core; the failure when it does not stop.
fn stop(ctx: &Ctx, step: &'static str) -> Result<bool, Failure> {
    match manage::stop_core(ctx) {
        StopResult::NotRunning | StopResult::Stale => Ok(false),
        StopResult::Stopped => Ok(true),
        StopResult::OldCore => Err(failure(
            step,
            "a core started with alweice-hub serve is running; stop it with Ctrl+C in its terminal",
        )),
        StopResult::Failed(pid) => Err(failure(
            step,
            format!("Alweice Hub is still running (pid {pid})"),
        )),
    }
}

/// What this run changed, to undo on failure and to report.
struct Install<'a, 'b> {
    ctx: &'a Ctx<'b>,
    version: String,
    with_web: bool,
    port: Option<PortArg>,
    /// `--update`: run by `alweice-hub update`.
    update: bool,
    /// `--web-archive`: the web app to put in instead of downloading it (`--update` only).
    web_archive: Option<PathBuf>,
    fresh: bool,
    /// `bin/VERSION` as the swap step found it, before changing anything.
    old_version: Option<String>,
    /// Set when this run renamed the installed set to `*.old`: its version and whether its
    /// core was running.
    swapped: Option<(Option<String>, bool)>,
    /// Set once this run's backup of `hub.db` (or its "no database" marker) is complete: from
    /// then on a failure puts the database back.
    db_backed_up: bool,
    path_added: bool,
    /// Whether PATH had `bin` before this run (`None` until the PATH step looked).
    path_was_there: Option<bool>,
    /// The Run value or the enabled state before this run changed it (`Some` once changed).
    login_before: Option<Option<String>>,
    unit_written: bool,
    started: bool,
    notes: Vec<String>,
}

impl<'a, 'b> Install<'a, 'b> {
    fn bin(&self) -> PathBuf {
        paths::bin_dir(&self.ctx.data_dir)
    }

    /// Step 3.
    fn recover(&self) -> Result<(), Failure> {
        recover(self.ctx).map(|_| ())
    }

    /// Step 5: a fresh install writes the settings; otherwise they stay as the user has them
    /// (`--port auto` then asks for nothing).
    fn config(&mut self) -> Result<Config, Failure> {
        let data_dir = &self.ctx.data_dir;
        let current = config::load(data_dir).map_err(|m| failure("config", m))?;
        if !self.fresh {
            if let Some(PortArg::Number(port)) = self.port
                && port != current.port
            {
                println!(
                    "Port is already set to {}; change it with alweice-hub config set port {port}.",
                    current.port
                );
            }
            return Ok(current);
        }
        let port = match self.port {
            None => core_config::DEFAULT_PORT,
            Some(PortArg::Number(port)) => port,
            Some(PortArg::Auto) => {
                let (first, count) = auto_ports();
                pick_port(first, count, port_free)
            }
        };
        let wanted = Config {
            autostart: true,
            port,
            ..Config::default()
        };
        self.ctx
            .platform
            .create_private_dir(data_dir)
            .map_err(io_failure("config", data_dir))?;
        for key in [Key::Autostart, Key::Port] {
            core_config::set(data_dir, key, &wanted)
                .map_err(|e| failure("config", e.to_string()))?;
        }
        Ok(wanted)
    }

    /// Step 6: this version into `bin/`, unless it is there already.
    fn swap(&mut self) -> Result<(), Failure> {
        let data_dir = self.ctx.data_dir.clone();
        let exe = paths::installed_exe(&data_dir);
        let me = std::env::current_exe().map_err(|e| failure("copy", e.to_string()))?;
        let same_file = fs::canonicalize(&me).ok() == fs::canonicalize(&exe).ok() && exe.is_file();
        let old_version = installed_version(&data_dir);
        self.old_version.clone_from(&old_version);
        if same_file || (exe.is_file() && old_version.as_deref() == Some(self.version.as_str())) {
            if old_version.as_deref() != Some(self.version.as_str()) {
                let file = self.bin().join(VERSION_FILE);
                fs::write(&file, format!("{}\n", self.version))
                    .map_err(io_failure("copy", &file))?;
            }
            return Ok(());
        }
        let was_running = stop(self.ctx, "stop")?;
        let bin = self.bin();
        fs::create_dir_all(&bin).map_err(io_failure("copy", &bin))?;
        let had_web = paths::installed_web_dir(&data_dir).exists();
        // From here on a failure puts the old set back (and starts it again when it ran).
        self.swapped = Some((old_version, was_running));
        backup_db(&data_dir)
            .map_err(|(path, e)| failure("backup", format!("{}: {e}", path.display())))?;
        self.db_backed_up = true;
        for member in set_members(&data_dir) {
            if fs::symlink_metadata(&member).is_ok() {
                rename_retry(&member, &old_of(&member)).map_err(io_failure("copy", &member))?;
            }
        }
        fs::copy(&me, &exe).map_err(io_failure("copy", &exe))?;
        version::copy_sidecars(&me, &exe).map_err(io_failure("copy", &exe))?;
        if had_web {
            // Renamed to `*.old` above, so the folder is not there now.
            let web_dir = paths::installed_web_dir(&data_dir);
            if !self.update {
                let work = bin.join("alweice-web.download");
                web::fetch(&self.version, &work, &web_dir).map_err(|m| failure("web", m))?;
            } else if let Some(archive) = &self.web_archive {
                hub_client::release::extract_web(archive, &web_dir)
                    .map_err(|e| failure("web", e.to_string()))?;
            } else {
                return Err(failure(
                    "web",
                    "the web app is installed but --web-archive was not given",
                ));
            }
        }
        let file = bin.join(VERSION_FILE);
        fs::write(&file, format!("{}\n", self.version)).map_err(io_failure("copy", &file))
    }

    /// Step 7.
    fn path(&mut self) -> Result<(), Failure> {
        let names = self
            .ctx
            .os_names()
            .map_err(|e| failure("path", e.to_string()))?;
        self.path_was_there = Some(self.ctx.platform.user_path_contains(
            &self.bin(),
            &self.ctx.data_dir,
            &names,
        ));
        self.path_added = self
            .ctx
            .platform
            .user_path_add(&self.bin(), &self.ctx.data_dir, &names)
            .map_err(|e| failure("path", e.to_string()))?;
        Ok(())
    }

    /// Step 8: Linux always gets the unit (so `start` goes through systemd); the login start
    /// item is made sure of only when the setting is on.
    fn autostart(&mut self, config: &Config) -> Result<(), Failure> {
        let ctx = self.ctx;
        let p = ctx.platform;
        let mechanism = ctx.mechanism();
        if mechanism == Mechanism::UserService {
            if ctx.data_dir.to_string_lossy().contains('$') {
                return Err(failure("autostart", p.dollar_in_path_message()));
            }
            self.unit_written = !p.user_unit_exists(&ctx.names.service);
            p.write_user_unit(&ctx.names.service, &autostart::unit_contents(&ctx.data_dir))
                .map_err(|e| failure("autostart", e.to_string()))?;
        }
        if mechanism == Mechanism::None {
            self.notes.push(p.no_autostart_message().to_string());
            return Ok(());
        }
        if !config.autostart {
            return Ok(());
        }
        match mechanism {
            Mechanism::RunValue => {
                let name = &ctx.names.run_value;
                let wanted = autostart::run_value_command(&ctx.data_dir);
                let current = p
                    .run_value_get(name)
                    .map_err(|e| failure("autostart", e.to_string()))?;
                if current.as_deref() != Some(wanted.as_str()) {
                    p.run_value_set(name, &wanted)
                        .map_err(|e| failure("autostart", e.to_string()))?;
                    self.login_before = Some(current);
                }
            }
            Mechanism::UserService => {
                let service = &ctx.names.service;
                if !p.user_unit_enabled(service) {
                    p.enable_user_unit(service)
                        .map_err(|e| failure("autostart", e.to_string()))?;
                    self.login_before = Some(None);
                }
                self.notes.extend(autostart::linger_note(p));
            }
            Mechanism::None => {}
        }
        Ok(())
    }

    /// Steps 9 and 10: the core of this version running and answering, and its port. In
    /// `--update` mode, when the core was not running before, it is not started: the installed
    /// executable has to say it is this version instead (no port then).
    fn start(&mut self) -> Result<Option<u16>, Failure> {
        let ctx = self.ctx;
        if self.update {
            let was_running = match &self.swapped {
                Some((_, was_running)) => *was_running,
                // Nothing was swapped (this version was there already): whether it runs now.
                None => manage::running_core(ctx).is_some(),
            };
            if !was_running {
                let exe = paths::installed_exe(&ctx.data_dir);
                check_reported(&exe, exe_version(&exe).as_deref(), &self.version)?;
                return Ok(None);
            }
        }
        if let Some((_, info)) = manage::running_core(ctx)
            && info.version != self.version
        {
            stop(ctx, "start")?;
        }
        let port = match manage::start_core(ctx) {
            Ok(Started::Already(port)) => port,
            Ok(Started::Now(port)) => {
                self.started = true;
                port
            }
            Err(StartError::PortInUse(port)) => {
                return Err(failure(
                    "start",
                    format!(
                        "Port {port} is in use. Run the install command again with --port <port> \
                         (Windows: set $env:ALWEICE_HUB_PORT first)."
                    ),
                ));
            }
            Err(StartError::Config(message)) => return Err(failure("start", message)),
            Err(StartError::Failed(reason)) => {
                return Err(failure(
                    "start",
                    match reason {
                        Some(r) => format!("Alweice Hub did not start: {r}"),
                        None => "Alweice Hub did not start".to_string(),
                    },
                ));
            }
        };
        let deadline = Instant::now() + VERIFY_WAIT;
        loop {
            let reported = manage::running_core(ctx).map(|(_, info)| info.version);
            if reported.as_deref() == Some(self.version.as_str()) {
                return Ok(Some(port));
            }
            if Instant::now() >= deadline {
                return Err(failure(
                    "verify",
                    match reported {
                        Some(v) => format!(
                            "the core at {} reports version {v}, not {}",
                            manage::url(port),
                            self.version
                        ),
                        None => format!("the core at {} does not answer", manage::url(port)),
                    },
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn web(&mut self) -> Result<(), Failure> {
        if !self.with_web || paths::installed_web(&self.ctx.data_dir).0 {
            return Ok(());
        }
        web::install_locked(self.ctx).map_err(|m| failure("web", m))?;
        Ok(())
    }

    fn steps(&mut self) -> Result<Option<u16>, Stopped> {
        self.recover()?;
        self.fresh = !paths::installed_exe(&self.ctx.data_dir).is_file();
        // Never over a newer version; nothing has been changed yet.
        if !self.fresh
            && let Some(installed) = installed_version(&self.ctx.data_dir)
            && let Some(message) = newer_installed(&installed, &self.version)
        {
            return Err(Stopped::Refused(message));
        }
        let config = self.config()?;
        self.swap()?;
        self.path()?;
        self.autostart(&config)?;
        let port = self.start()?;
        self.web()?;
        delete_olds(&self.ctx.data_dir);
        let _ = delete_db_backups(&self.ctx.data_dir);
        Ok(port)
    }

    /// Undoes what this run did, as far as it can. Login start and PATH go back to how they were
    /// in every case; a fresh install then loses `bin/`, an update gets its old set back.
    fn undo(&mut self, mut failed: Failure) -> Undone {
        let ctx = self.ctx;
        let p = ctx.platform;
        // Only a core this run started; one that was running already is not this run's.
        if self.fresh && self.started {
            let _ = manage::stop_core(ctx);
        }
        if let Some(before) = self.login_before.take() {
            let _ = match (ctx.mechanism(), before) {
                (Mechanism::RunValue, Some(cmd)) => p.run_value_set(&ctx.names.run_value, &cmd),
                (Mechanism::RunValue, None) => p.run_value_remove(&ctx.names.run_value),
                _ => p.disable_user_unit(&ctx.names.service),
            };
        }
        if self.unit_written {
            let _ = p.disable_user_unit(&ctx.names.service);
            let _ = p.remove_user_unit(&ctx.names.service);
        }
        // Also after a PATH step that failed halfway (one start file written, the next not).
        if self.path_was_there == Some(false)
            && let Ok(names) = ctx.os_names()
        {
            let _ = p.user_path_remove(&self.bin(), &ctx.data_dir, &names);
        }
        let mut repair = None;
        let mut kept = None;
        // The database goes back with the set, once the core that may have changed it is
        // stopped. A fresh install has no old version to go back to, so nothing more is said.
        if self.fresh {
            if self.db_backed_up {
                // Any core running now is this run's (the swap stopped the one before), also
                // one whose start timed out or that systemd restarts: stop it first.
                let _ = manage::stop_core(ctx);
                let _ = restore_db(&ctx.data_dir);
            }
            let _ = remove_any(&self.bin());
        } else if let Some((old_version, was_running)) = self.swapped.take() {
            let _ = manage::stop_core(ctx);
            let db_restored = !self.db_backed_up || restore_db(&ctx.data_dir).is_ok();
            let bin_restored = restore_olds(&ctx.data_dir).is_ok();
            // The old core starts only on what is its own: not on a database the new version
            // may have upgraded, nor with a set that is partly the new version's.
            let restarted = (bin_restored && db_restored && (was_running || self.started))
                .then(|| manage::start_core(ctx).is_ok());
            let (back, line) =
                rollback_outcome(bin_restored, db_restored, restarted, old_version.as_deref());
            if back && let Some(v) = old_version {
                failed.reason = format!("{}. Kept {v}.", failed.reason.trim_end_matches('.'));
                kept = Some(v);
            }
            repair = line;
        }
        Undone {
            failed,
            repair,
            kept,
        }
    }

    fn report(&self, port: Option<u16>) {
        if self.update {
            match &self.old_version {
                Some(old) => println!("Updated Alweice Hub from {old} to {}.", self.version),
                None => println!("Updated Alweice Hub to {}.", self.version),
            }
            if let Some(port) = port {
                let url = manage::url(port);
                println!("Alweice Hub {} is running at {url}.", self.version);
            }
            return;
        }
        // Without `--update` the core is always started, so there is a port.
        let Some(port) = port else { return };
        let url = manage::url(port);
        println!("Alweice Hub {} is running at {url}.", self.version);
        if paths::installed_web(&self.ctx.data_dir).0 {
            println!("Web app: {url}");
            println!("{}", web::PASSWORD_HINT);
        } else {
            println!("Install the web app with: alweice-hub web install");
        }
        for note in &self.notes {
            println!("{note}");
        }
        if self.path_added {
            println!("Open a new terminal to use the alweice-hub command.");
        }
    }
}

/// What `undo` left: the failure to report, the line to print after it when the old version
/// could not be put back, and the old version when it was.
struct Undone {
    failed: Failure,
    repair: Option<String>,
    kept: Option<String>,
}

/// Whether a rollback kept the old version, and the line to print when it did not: the old set
/// or `hub.db` could not be put back, or the old core, started again (`restarted` is `Some`),
/// did not answer. `restarted` is `None` when the old core was not to be started, or was not
/// because something could not be put back (which the other two already say).
fn rollback_outcome(
    bin_restored: bool,
    db_restored: bool,
    restarted: Option<bool>,
    old: Option<&str>,
) -> (bool, Option<String>) {
    if bin_restored && db_restored && restarted != Some(false) {
        return (true, None);
    }
    let old = old.unwrap_or("the previous version");
    (
        false,
        Some(format!(
            "Could not go back to {old}; run the install command again to repair."
        )),
    )
}

/// `Install failed at …`, or `Update failed at …` in `--update` mode.
fn failure_line(ctx: &Ctx, f: &Failure, update: bool) -> String {
    format!(
        "{} failed at {}: {}. Log: {}",
        if update { "Update" } else { "Install" },
        f.step,
        f.reason.trim_end_matches('.'),
        paths::log_file(&ctx.data_dir).display()
    )
}

/// Prints a step's failure (and the repair line after it when the rollback failed) and records
/// it; `kept` is the version a rollback put back.
fn fail(
    ctx: &Ctx,
    record: &Record,
    f: &Failure,
    update: bool,
    repair: Option<String>,
    kept: Option<String>,
) -> ExitCode {
    let mut lines = vec![failure_line(ctx, f, update)];
    let rollback_failed = repair.is_some();
    lines.extend(repair);
    record.fail(&lines, |message| Failed {
        step: Some(f.step.to_string()),
        message,
        log: Some(log_text(ctx)),
        kept,
        rollback_failed,
    })
}

/// `install`; with `update`, the `--update` mode `alweice-hub update` runs, which may also
/// give `result_file` for how a failure ended (`update` itself records a success).
pub fn run(
    ctx: &Ctx,
    port: Option<PortArg>,
    with_web: bool,
    update: bool,
    web_archive: Option<PathBuf>,
    result_file: Option<PathBuf>,
) -> ExitCode {
    let record = Record::new(result_file.as_deref());
    if let Some(message) = hub_platform::os_too_old_message() {
        return fail(
            ctx,
            &record,
            &failure("platform", message),
            update,
            None,
            None,
        );
    }
    // Before recovering on purpose: an interrupted swap is put back by the install command,
    // which `update` asks the user to run; this mode does not do it for it.
    if update && !paths::installed_exe(&ctx.data_dir).is_file() {
        return record.fail(
            &["install --update needs an installed Alweice Hub.".to_string()],
            Failed::plain,
        );
    }
    // `--update` never takes the lock: the `update` that runs it holds it (taking it here
    // would be refused).
    let _lock = if update {
        None
    } else {
        match install_lock::acquire(&ctx.data_dir) {
            Ok(lock) => Some(lock),
            Err(LockError::Busy) => {
                eprintln!("{}", install_lock::BUSY);
                return ExitCode::FAILURE;
            }
            Err(e) => {
                return fail(
                    ctx,
                    &record,
                    &failure("lock", e.to_string()),
                    update,
                    None,
                    None,
                );
            }
        }
    };
    let mut install = Install {
        ctx,
        version: version::current(),
        with_web: with_web && !update,
        port,
        update,
        web_archive,
        fresh: false,
        old_version: None,
        swapped: None,
        db_backed_up: false,
        path_added: false,
        path_was_there: None,
        login_before: None,
        unit_written: false,
        started: false,
        notes: Vec::new(),
    };
    match install.steps() {
        Ok(port) => {
            install.report(port);
            ExitCode::SUCCESS
        }
        Err(Stopped::Refused(message)) => record.fail(&[message], Failed::plain),
        Err(Stopped::Failed(f)) => {
            let undone = install.undo(f);
            fail(
                ctx,
                &record,
                &undone.failed,
                update,
                undone.repair,
                undone.kept,
            )
        }
    }
}

#[cfg(test)]
mod tests;
