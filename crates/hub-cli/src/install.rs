//! `alweice-hub install` (hidden; the install scripts run it): puts the running executable into
//! `<data folder>/bin/`, adds `bin` to the user's PATH, registers login start, starts the core and
//! checks that the core answering is this version.
//!
//! Run again over an install, it brings it to this version when this version is newer (stop the
//! core, back up `hub.db`, rename the installed set to `*.old`, put the new files in, write
//! `bin/VERSION` last, start), refuses when the installed version is newer, and fills in what is
//! missing (PATH, login start as the setting says, the core running). The settings are written
//! only by a fresh install. A failure undoes what this run did: a fresh install leaves no `bin/`,
//! PATH entry or login start item; an update puts the old set and `hub.db` back and starts it
//! again.
//!
//! One of the two places the CLI changes the data folder itself (with `uninstall.rs`): there is
//! no core to ask while installing. Of the core it uses only `hub_core::config`; `hub.db` is
//! copied and renamed as files, never opened.
//!
//! Written here so nobody reads it as an oversight: no signature check here (only `SHA256SUMS`;
//! `alweice-hub update` checks the signature before it runs this) and no way to install a chosen
//! or an older version.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use hub_client::install_lock::{self, LockError};
use hub_client::version::Version;
use hub_core::config::{self as core_config, Config, Key};

use crate::autostart::{self, Ctx, Mechanism};
use crate::manage::{self, StartError, Started, StopResult};
use crate::web::{self, remove_any, rename_retry};
use crate::{config, paths, version};

/// How long the new core has to report this version.
const VERIFY_WAIT: Duration = Duration::from_secs(30);
const VERSION_FILE: &str = "VERSION";
const OLD: &str = ".old";

/// A step that failed: its name (`platform`, `lock`, `recover`, `config`, `stop`, `copy`, `web`,
/// `path`, `autostart`, `start`, `verify`) and why.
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

/// `<path>.old`.
fn old_of(path: &Path) -> PathBuf {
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
fn olds(data_dir: &Path) -> Vec<PathBuf> {
    set_members(data_dir)
        .into_iter()
        .filter(|m| fs::symlink_metadata(old_of(m)).is_ok())
        .collect()
}

/// What `<exe> --version` says, without the program name (its last word).
///
/// The one place the `--version` output is read: everywhere else the installed version is
/// `bin/VERSION` (SPEC D7). Recovering an interrupted swap (step 3) needs what the executable
/// itself is, to tell whether `bin/VERSION` belongs to it.
fn exe_version(exe: &Path) -> Option<String> {
    let out = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v = text.trim().rsplit(' ').next()?.to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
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
    port: Option<u16>,
    fresh: bool,
    /// Set when this run renamed the installed set to `*.old`: its version and whether its
    /// core was running.
    swapped: Option<(Option<String>, bool)>,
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

    /// Step 3: a swap a previous run did not finish is put back first, or, when it did
    /// finish (`bin/VERSION` is what the executable says), its leftovers are deleted.
    fn recover(&self) -> Result<(), Failure> {
        if olds(&self.ctx.data_dir).is_empty() {
            return Ok(());
        }
        let data_dir = &self.ctx.data_dir;
        let exe = paths::installed_exe(data_dir);
        let finished = match installed_version(data_dir) {
            Some(v) => exe.is_file() && exe_version(&exe).as_deref() == Some(v.as_str()),
            None => false,
        };
        if finished {
            delete_olds(data_dir);
            return Ok(());
        }
        stop(self.ctx, "recover")?;
        restore_olds(data_dir).map_err(|e| failure("recover", e.to_string()))
    }

    /// Step 5: a fresh install writes the settings; otherwise they stay as the user has them.
    fn config(&mut self) -> Result<Config, Failure> {
        let data_dir = &self.ctx.data_dir;
        let current = config::load(data_dir).map_err(|m| failure("config", m))?;
        if !self.fresh {
            if let Some(port) = self.port
                && port != current.port
            {
                println!(
                    "Port is already set to {}; change it with alweice-hub config set port {port}.",
                    current.port
                );
            }
            return Ok(current);
        }
        let wanted = Config {
            autostart: true,
            port: self.port.unwrap_or(core_config::DEFAULT_PORT),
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
        // From here on a failure puts the old set back.
        self.swapped = Some((old_version, was_running));
        for member in set_members(&data_dir) {
            if fs::symlink_metadata(&member).is_ok() {
                rename_retry(&member, &old_of(&member)).map_err(io_failure("copy", &member))?;
            }
        }
        fs::copy(&me, &exe).map_err(io_failure("copy", &exe))?;
        version::copy_sidecars(&me, &exe).map_err(io_failure("copy", &exe))?;
        if had_web {
            let web_dir = paths::installed_web_dir(&data_dir);
            let work = bin.join("alweice-web.download");
            web::fetch(&self.version, &work, &web_dir).map_err(|m| failure("web", m))?;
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

    /// Steps 9 and 10: the core of this version running and answering.
    fn start(&mut self) -> Result<u16, Failure> {
        let ctx = self.ctx;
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
                return Ok(port);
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

    fn steps(&mut self) -> Result<u16, Stopped> {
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
        Ok(port)
    }

    /// Undoes what this run did, as far as it can; the failure to report. Login start and PATH
    /// go back to how they were in every case; a fresh install then loses `bin/`, an update
    /// gets its old set back.
    fn undo(&mut self, mut failed: Failure) -> Failure {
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
        if self.fresh {
            let _ = remove_any(&self.bin());
        } else if let Some((old_version, was_running)) = self.swapped.take() {
            let _ = manage::stop_core(ctx);
            let restored = restore_olds(&ctx.data_dir).is_ok();
            if restored && (was_running || self.started) {
                let _ = manage::start_core(ctx);
            }
            if restored && let Some(v) = old_version {
                failed.reason = format!("{}. Kept {v}.", failed.reason.trim_end_matches('.'));
            }
        }
        failed
    }

    fn report(&self, port: u16) {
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

fn print_failure(ctx: &Ctx, f: &Failure) -> ExitCode {
    eprintln!(
        "Install failed at {}: {}. Log: {}",
        f.step,
        f.reason.trim_end_matches('.'),
        paths::log_file(&ctx.data_dir).display()
    );
    ExitCode::FAILURE
}

pub fn run(ctx: &Ctx, port: Option<u16>, with_web: bool) -> ExitCode {
    if let Some(message) = hub_platform::os_too_old_message() {
        return print_failure(ctx, &failure("platform", message));
    }
    let _lock = match install_lock::acquire(&ctx.data_dir) {
        Ok(lock) => lock,
        Err(LockError::Busy) => {
            eprintln!("{}", install_lock::BUSY);
            return ExitCode::FAILURE;
        }
        Err(e) => return print_failure(ctx, &failure("lock", e.to_string())),
    };
    let mut install = Install {
        ctx,
        version: version::current(),
        with_web,
        port,
        fresh: false,
        swapped: None,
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
        Err(Stopped::Refused(message)) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
        Err(Stopped::Failed(f)) => {
            let f = install.undo(f);
            print_failure(ctx, &f)
        }
    }
}
