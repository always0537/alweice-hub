use std::fs;
use std::io::{self, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use hub_base::stop::{NO_RETURN_FILE, StopReason};
use hub_client::install_lock::{self, LockError};
use hub_client::version::Version;
use hub_core::config::{self as core_config, Config, Key};

use crate::autostart::{self, Ctx, Mechanism};
use crate::manage::{self, StartError, Started, StopResult};
use crate::update::{Record, log_text};
use crate::update_result::Failed;
use crate::web::{self, remove_any, rename_retry};
use crate::{config, paths, version};

const VERIFY_WAIT: Duration = Duration::from_secs(30);
const VERSION_WAIT: Duration = Duration::from_secs(10);
const VERSION_FILE: &str = "VERSION";
const OLD: &str = ".old";

const AUTO_PORTS: u16 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortArg {
    Number(u16),
    Auto,
}

pub fn parse_port(value: &str) -> Result<PortArg, String> {
    if value == "auto" {
        return Ok(PortArg::Auto);
    }
    match value.parse::<u16>() {
        Ok(0) | Err(_) => Err("expected a port from 1 to 65535, or auto".to_string()),
        Ok(port) => Ok(PortArg::Number(port)),
    }
}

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

fn port_stays(asked: Option<PortArg>, current: u16) -> Option<String> {
    let Some(PortArg::Number(port)) = asked else {
        return None;
    };
    (port != current).then(|| {
        format!(
            "Port is already set to {current}; change it with alweice-hub config set port {port}."
        )
    })
}

fn port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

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

#[derive(Debug)]
pub struct Failure {
    pub step: &'static str,
    pub reason: String,
}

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

pub fn installed_version(data_dir: &Path) -> Option<String> {
    fs::read_to_string(paths::bin_dir(data_dir).join(VERSION_FILE))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

const DB: &str = "hub.db";
const DB_WAL: &str = "hub.db-wal";
const DB_SHM: &str = "hub.db-shm";
const DB_BAK: &str = "hub.db.bak";
const DB_WAL_BAK: &str = "hub.db-wal.bak";
const DB_NONE: &str = "hub.db.bak-none";
const PART: &str = ".part";

fn part_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(PART);
    PathBuf::from(name)
}

fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn db_backups(data_dir: &Path) -> Vec<PathBuf> {
    [DB_BAK, DB_WAL_BAK, DB_NONE]
        .iter()
        .flat_map(|name| {
            let file = data_dir.join(name);
            [part_of(&file), file]
        })
        .collect()
}

fn delete_db_backups(data_dir: &Path) -> Result<(), (PathBuf, io::Error)> {
    let mut first_error = None;
    for file in db_backups(data_dir) {
        if let Err(e) = remove_any(&file) {
            first_error.get_or_insert((file, e));
        }
    }
    first_error.map_or(Ok(()), Err)
}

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

pub(crate) fn old_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(OLD);
    PathBuf::from(name)
}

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

pub(crate) fn olds(data_dir: &Path) -> Vec<PathBuf> {
    set_members(data_dir)
        .into_iter()
        .filter(|m| fs::symlink_metadata(old_of(m)).is_ok())
        .collect()
}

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
    let mut out = Vec::new();
    child.stdout.take()?.read_to_end(&mut out).ok()?;
    let text = String::from_utf8_lossy(&out);
    let v = text.trim().rsplit(' ').next()?.to_string();
    (status.success() && !v.is_empty()).then_some(v)
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recovered {
    Nothing,
    Finished,
    PutBack,
}

pub(crate) fn swap_finished(data_dir: &Path) -> bool {
    let exe = paths::installed_exe(data_dir);
    match installed_version(data_dir) {
        Some(v) => exe.is_file() && exe_version(&exe).as_deref() == Some(v.as_str()),
        None => false,
    }
}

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
    // Without a backup or the marker the database stays: older versions made no backups.
    match restore_db(data_dir).and_then(|()| restore_olds(data_dir)) {
        Ok(()) => Ok(Recovered::PutBack),
        Err(e) => {
            leave_the_sessions_ended(data_dir);
            Err(failure("recover", e.to_string()))
        }
    }
}

pub(crate) fn leave_the_sessions_ended(data_dir: &Path) {
    let file = data_dir.join(NO_RETURN_FILE);
    if let Err(e) = fs::write(&file, "") {
        eprintln!("{}: {e}", file.display());
    }
}

fn stop_core(ctx: &Ctx) -> StopResult {
    manage::stop_core(ctx, Some(StopReason::Update))
}

fn stop(ctx: &Ctx, step: &'static str) -> Result<bool, Failure> {
    match stop_core(ctx) {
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

// Where `sh` is bash, install.sh deletes the folder of `from` once the Hub ends its terminal.
fn copy_opened(from: &mut fs::File, to: &Path) -> io::Result<()> {
    let mut copy = fs::File::create(to)?;
    copy.set_permissions(from.metadata()?.permissions())?;
    io::copy(from, &mut copy).map(|_| ())
}

struct Install<'a, 'b> {
    ctx: &'a Ctx<'b>,
    version: String,
    with_web: bool,
    port: Option<PortArg>,
    update: bool,
    web_archive: Option<PathBuf>,
    fresh: bool,
    old_version: Option<String>,
    swapped: Option<(Option<String>, bool)>,
    db_backed_up: bool,
    path_added: bool,
    path_was_there: Option<bool>,
    login_before: Option<Option<String>>,
    unit_written: bool,
    started: bool,
    notes: Vec<String>,
}

impl<'a, 'b> Install<'a, 'b> {
    fn bin(&self) -> PathBuf {
        paths::bin_dir(&self.ctx.data_dir)
    }

    fn recover(&self) -> Result<(), Failure> {
        recover(self.ctx).map(|_| ())
    }

    fn config(&mut self) -> Result<Config, Failure> {
        let data_dir = &self.ctx.data_dir;
        let current = config::load(data_dir).map_err(|m| failure("config", m))?;
        if !self.fresh {
            if let Some(line) = port_stays(self.port, current.port) {
                println!("{line}");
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
        let mut new_exe = fs::File::open(&me).map_err(io_failure("copy", &me))?;
        let was_running = stop(self.ctx, "stop")?;
        let bin = self.bin();
        fs::create_dir_all(&bin).map_err(io_failure("copy", &bin))?;
        let had_web = paths::installed_web_dir(&data_dir).exists();
        self.swapped = Some((old_version, was_running));
        backup_db(&data_dir)
            .map_err(|(path, e)| failure("backup", format!("{}: {e}", path.display())))?;
        self.db_backed_up = true;
        for member in set_members(&data_dir) {
            if fs::symlink_metadata(&member).is_ok() {
                rename_retry(&member, &old_of(&member)).map_err(io_failure("copy", &member))?;
            }
        }
        copy_opened(&mut new_exe, &exe).map_err(io_failure("copy", &exe))?;
        version::copy_sidecars(&me, &exe).map_err(io_failure("copy", &exe))?;
        if had_web {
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

    fn start(&mut self) -> Result<Option<u16>, Failure> {
        let ctx = self.ctx;
        if self.update {
            let was_running = match &self.swapped {
                Some((_, was_running)) => *was_running,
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

    fn undo(&mut self, mut failed: Failure) -> Undone {
        let ctx = self.ctx;
        let p = ctx.platform;
        if self.fresh && self.started {
            let _ = stop_core(ctx);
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
        if self.path_was_there == Some(false)
            && let Ok(names) = ctx.os_names()
        {
            let _ = p.user_path_remove(&self.bin(), &ctx.data_dir, &names);
        }
        let mut repair = None;
        let mut kept = None;
        if self.fresh {
            if self.db_backed_up {
                // systemd may have started a failed core again.
                let _ = stop_core(ctx);
                let _ = restore_db(&ctx.data_dir);
            }
            let _ = remove_any(&self.bin());
        } else if let Some((old_version, was_running)) = self.swapped.take() {
            let _ = stop_core(ctx);
            let db_restored = !self.db_backed_up || restore_db(&ctx.data_dir).is_ok();
            let bin_restored = restore_olds(&ctx.data_dir).is_ok();
            let restarted = (bin_restored && db_restored && (was_running || self.started))
                .then(|| manage::start_core(ctx).is_ok());
            let (back, line) =
                rollback_outcome(bin_restored, db_restored, restarted, old_version.as_deref());
            if !back {
                leave_the_sessions_ended(&ctx.data_dir);
            }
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

struct Undone {
    failed: Failure,
    repair: Option<String>,
    kept: Option<String>,
}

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

fn failure_line(ctx: &Ctx, f: &Failure, update: bool) -> String {
    format!(
        "{} failed at {}: {}. Log: {}",
        if update { "Update" } else { "Install" },
        f.step,
        f.reason.trim_end_matches('.'),
        paths::log_file(&ctx.data_dir).display()
    )
}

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

pub fn run(
    ctx: &Ctx,
    port: Option<PortArg>,
    with_web: bool,
    update: bool,
    web_archive: Option<PathBuf>,
    result_file: Option<PathBuf>,
) -> ExitCode {
    let record = Record::that_goes_on(result_file.as_deref());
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
    if update && !paths::installed_exe(&ctx.data_dir).is_file() {
        return record.fail(
            &["install --update needs an installed Alweice Hub.".to_string()],
            Failed::plain,
        );
    }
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
