//! `alweice-hub start`, `stop`, `restart` and `status`: the core in the background.
//!
//! They talk to the core only through `GET /api/hub` and `POST /api/hub/stop` (and
//! `GET /api/auth/state` to see a new core answer), which every core version answers, so they
//! work across versions. A forced end only hits the process `core.json` names when the OS
//! reports the same creation time for that pid and, when the core answers, the core reports the
//! same pid.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hub_client::{Client, CoreFile, HubInfo, Timeouts, read_core_file};
use serde_json::json;

use crate::autostart::{self, Ctx, LoginState};
use crate::config::{self, Config};
use crate::paths;
use crate::update_check;

/// Connect within 1 s, answer within 3 s.
pub const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(1),
    request: Duration::from_secs(3),
    scan: Duration::from_secs(3),
    remove: Duration::from_secs(3),
};
/// How long `start` waits for the new core to answer.
const START_WAIT: Duration = Duration::from_secs(30);
/// How long `stop` waits after asking the core to stop.
const STOP_WAIT: Duration = Duration::from_secs(10);
/// How long `stop` waits after `systemctl --user stop` (systemd kills it after 5 s).
const SERVICE_STOP_WAIT: Duration = Duration::from_secs(6);
/// How long `stop` waits after ending the process.
const KILL_WAIT: Duration = Duration::from_secs(3);
/// Two readings of a process's creation time this close apart are the same process.
const SAME_START_MS: u64 = 1000;
const POLL: Duration = Duration::from_millis(100);

pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/")
}

/// `GET /api/hub` from the core `core.json` names; `None` when it does not answer in time.
fn hub_info(ctx: &Ctx) -> Option<HubInfo> {
    Client::connect_any_version(&ctx.data_dir, TIMEOUTS)
        .ok()?
        .hub()
        .ok()
}

/// Whether something accepts connections on `127.0.0.1:<port>` within 1 s.
fn port_answers(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, TIMEOUTS.connect).is_ok()
}

/// What `core.json` tells about the core.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// No `core.json`, or its process is gone.
    NotRunning,
    /// Its pid is alive but is another process: another creation time, and nothing listens on
    /// its port. The core is not running; the file is left over (PRD-02 decision 26).
    Stale,
    Core(CoreFile),
}

pub fn recorded(ctx: &Ctx) -> Recorded {
    let Some(core) = read_core_file(&ctx.data_dir) else {
        return Recorded::NotRunning;
    };
    if !ctx.platform.is_alive(core.pid) {
        return Recorded::NotRunning;
    }
    if let Some(started_at) = core.started_at
        && !same_process(ctx, core.pid, started_at)
        && !port_answers(core.port)
    {
        return Recorded::Stale;
    }
    Recorded::Core(core)
}

/// The core `core.json` names, when its process is alive and it answers `GET /api/hub`.
pub fn running_core(ctx: &Ctx) -> Option<(CoreFile, HubInfo)> {
    let Recorded::Core(core) = recorded(ctx) else {
        return None;
    };
    let info = hub_info(ctx)?;
    Some((core, info))
}

/// Whether `pid` is still the process `core.json` recorded (same creation time, within 1 s).
pub(crate) fn same_process(ctx: &Ctx, pid: u32, started_at: u64) -> bool {
    ctx.platform
        .process_started_at(pid)
        .is_some_and(|t| t.abs_diff(started_at) <= SAME_START_MS)
}

/// Waits up to `limit` for the process to be gone: `pid` not alive, or (when it was the
/// recorded process to begin with) now another process.
fn wait_until_gone(ctx: &Ctx, pid: u32, started_at: u64, limit: Duration) -> bool {
    let was_ours = same_process(ctx, pid, started_at);
    let deadline = Instant::now() + limit;
    loop {
        if !ctx.platform.is_alive(pid) || (was_ours && !same_process(ctx, pid, started_at)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

fn load_config(ctx: &Ctx) -> Result<Config, ExitCode> {
    config::load(&ctx.data_dir).map_err(|message| {
        eprintln!("{message}");
        ExitCode::FAILURE
    })
}

/// What runs in the background: the installed executable when there is one, otherwise this one
/// (built from source, not installed).
fn core_exe(ctx: &Ctx) -> std::io::Result<PathBuf> {
    let installed = paths::installed_exe(&ctx.data_dir);
    if installed.is_file() {
        return Ok(installed);
    }
    std::env::current_exe()
}

/// How `start_core` ended well: the port the core answers on.
#[derive(Debug, PartialEq, Eq)]
pub enum Started {
    Already(u16),
    Now(u16),
}

/// Why `start_core` did not start the core.
#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    /// The message to print (`config.json` is not valid, the folder cannot be made).
    Config(String),
    PortInUse(u16),
    /// It did not come up; the reason when there is one.
    Failed(Option<String>),
}

/// Starts the core in the background unless it runs already; `start` and `install`.
pub fn start_core(ctx: &Ctx) -> Result<Started, StartError> {
    let config = config::load(&ctx.data_dir).map_err(StartError::Config)?;
    if let Some((core, _)) = running_core(ctx) {
        return Ok(Started::Already(core.port));
    }
    // Free right now? Only tried and let go; the core binds it again.
    if TcpListener::bind(("127.0.0.1", config.port)).is_err() {
        return Err(StartError::PortInUse(config.port));
    }
    ctx.platform
        .create_private_dir(&ctx.data_dir)
        .map_err(|e| {
            StartError::Config(format!(
                "Cannot create the data folder {}: {e}",
                ctx.data_dir.display()
            ))
        })?;
    let spawned = if ctx.service_managed() {
        ctx.platform
            .start_user_unit(&ctx.names.service)
            .map(|()| None)
    } else {
        core_exe(ctx).and_then(|exe| {
            let args: Vec<OsString> = vec![
                "serve".into(),
                "--data-dir".into(),
                ctx.data_dir.clone().into_os_string(),
            ];
            // Without HUB_PORT the core takes the port from config.json, like at login.
            ctx.platform
                .spawn_detached(&exe, &args, &ctx.data_dir, &["HUB_PORT"])
                .map(Some)
        })
    };
    let spawned = spawned.map_err(|e| StartError::Failed(Some(e.to_string())))?;
    wait_for_start(ctx, spawned)
        .map(Started::Now)
        .ok_or(StartError::Failed(None))
}

pub fn start(ctx: &Ctx) -> ExitCode {
    let log = paths::log_file(&ctx.data_dir);
    match start_core(ctx) {
        Ok(Started::Already(port)) => {
            println!("Alweice Hub is already running at {}.", url(port));
            ExitCode::SUCCESS
        }
        Ok(Started::Now(port)) => {
            println!("Alweice Hub is running at {}.", url(port));
            ExitCode::SUCCESS
        }
        Err(StartError::Config(message)) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
        Err(StartError::PortInUse(port)) => {
            eprintln!(
                "Port {port} is in use. Use alweice-hub config set port <port> to pick another."
            );
            ExitCode::FAILURE
        }
        Err(StartError::Failed(Some(e))) => {
            eprintln!("Alweice Hub did not start: {e}. Log: {}", log.display());
            ExitCode::FAILURE
        }
        Err(StartError::Failed(None)) => {
            eprintln!("Alweice Hub did not start. Log: {}", log.display());
            ExitCode::FAILURE
        }
    }
}

/// Polls until the new core answers `GET /api/auth/state`; its port. `spawned` is the pid of a
/// process this command started (`None` when systemd started it), which must be the one that
/// wrote `core.json`; when it exits, waiting stops.
fn wait_for_start(ctx: &Ctx, spawned: Option<u32>) -> Option<u16> {
    let deadline = Instant::now() + START_WAIT;
    while Instant::now() < deadline {
        if let Some(core) = read_core_file(&ctx.data_dir) {
            let ours = spawned.is_none_or(|pid| pid == core.pid);
            if ours
                && ctx.platform.is_alive(core.pid)
                && Client::connect_any_version(&ctx.data_dir, TIMEOUTS)
                    .and_then(|c| c.auth_state())
                    .is_ok()
            {
                return Some(core.port);
            }
        }
        if spawned.is_some_and(|pid| !ctx.platform.is_alive(pid)) {
            return None;
        }
        std::thread::sleep(POLL);
    }
    None
}

/// How `stop` ended.
#[derive(Debug, PartialEq, Eq)]
pub enum StopResult {
    NotRunning,
    /// Not running, and the left-over `core.json` was deleted.
    Stale,
    Stopped,
    /// `core.json` has no creation time: a PRD-01 `serve` without the stop endpoint.
    OldCore,
    Failed(u32),
}

pub fn stop_core(ctx: &Ctx) -> StopResult {
    let core = match recorded(ctx) {
        Recorded::NotRunning => return StopResult::NotRunning,
        // The process with that pid is not touched.
        Recorded::Stale => {
            let _ = std::fs::remove_file(ctx.data_dir.join(hub_client::CORE_FILE));
            return StopResult::Stale;
        }
        Recorded::Core(core) => core,
    };
    let Some(started_at) = core.started_at else {
        return StopResult::OldCore;
    };
    let pid = core.pid;

    // 1. Ask. A core that does not answer in time is stuck; go straight on.
    let asked = Client::connect_any_version(&ctx.data_dir, TIMEOUTS)
        .and_then(|c| c.stop())
        .is_ok();
    if asked && wait_until_gone(ctx, pid, started_at, STOP_WAIT) {
        return StopResult::Stopped;
    }

    // 2. Make it.
    if ctx.service_managed() {
        if ctx
            .platform
            .stop_user_unit_no_block(&ctx.names.service)
            .is_ok()
            && wait_until_gone(ctx, pid, started_at, SERVICE_STOP_WAIT)
        {
            return StopResult::Stopped;
        }
        return StopResult::Failed(pid);
    }
    if !may_terminate(ctx, &core, started_at) {
        return StopResult::Failed(pid);
    }
    if ctx.platform.terminate(pid).is_ok() && wait_until_gone(ctx, pid, started_at, KILL_WAIT) {
        return StopResult::Stopped;
    }
    StopResult::Failed(pid)
}

/// R2: the pid's creation time matches `core.json`, and when the core answers
/// `GET /api/hub` within 3 s, it reports the same pid. A core that accepts but never answers
/// counts as not answering.
pub fn may_terminate(ctx: &Ctx, core: &CoreFile, started_at: u64) -> bool {
    if !same_process(ctx, core.pid, started_at) {
        return false;
    }
    match hub_info(ctx) {
        Some(info) => info.pid == core.pid,
        None => true,
    }
}

pub fn stop(ctx: &Ctx) -> ExitCode {
    match stop_core(ctx) {
        StopResult::NotRunning => {
            println!("Alweice Hub is not running.");
            ExitCode::SUCCESS
        }
        StopResult::Stale => {
            println!("Alweice Hub is not running (removed a stale core.json).");
            ExitCode::SUCCESS
        }
        StopResult::Stopped => {
            println!("Stopped.");
            ExitCode::SUCCESS
        }
        StopResult::OldCore => {
            eprintln!(
                "This core was started with alweice-hub serve; stop it with Ctrl+C in its terminal."
            );
            ExitCode::FAILURE
        }
        StopResult::Failed(pid) => {
            eprintln!(
                "Could not stop Alweice Hub (pid {pid}). Log: {}",
                paths::log_file(&ctx.data_dir).display()
            );
            ExitCode::FAILURE
        }
    }
}

pub fn restart(ctx: &Ctx) -> ExitCode {
    if stop(ctx) != ExitCode::SUCCESS {
        return ExitCode::FAILURE;
    }
    start(ctx)
}

/// Everything `status` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub version: String,
    pub running: Option<HubInfo>,
    pub port: u16,
    pub setting: bool,
    pub login: LoginState,
    pub linger: Option<bool>,
    pub web: (bool, Option<String>),
    /// A newer release named by `update.json`, when the update check is on (text only).
    pub new_version: Option<String>,
    /// The running core's `hubId` from `core.json` (JSON only); `None` when it is not running.
    pub hub_id: Option<String>,
    /// The running core's `boundToSession` from `core.json` (JSON only); false when it is not
    /// running.
    pub bound_to_session: bool,
}

pub fn gather(ctx: &Ctx, config: &Config) -> Status {
    // Only a core that answers counts: a `core.json` left behind must not report an id.
    let (core, running) = running_core(ctx).unzip();
    Status {
        version: crate::version::current(),
        running,
        port: config.port,
        setting: config.autostart,
        login: autostart::state(ctx),
        linger: autostart::linger(ctx),
        web: paths::installed_web(&ctx.data_dir),
        new_version: update_check::new_version(
            config.update_check,
            update_check::read_latest(&ctx.data_dir),
            crate::install::installed_version(&ctx.data_dir).as_deref(),
        )
        .map(|v| v.to_string()),
        bound_to_session: core.as_ref().is_some_and(|c| c.bound_to_session),
        hub_id: core.and_then(|c| c.hub_id),
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

pub fn status_text(ctx: &Ctx, s: &Status) -> String {
    let mut out = format!("Version: {}\n", s.version);
    match &s.running {
        Some(info) => out.push_str(&format!(
            "Running: yes, pid {}, version {}\n",
            info.pid, info.version
        )),
        None => out.push_str("Running: no\n"),
    }
    out.push_str(&format!("Port: {}\n", s.port));
    out.push_str(&format!("Starts at login: {}\n", s.login.text()));
    if s.login != LoginState::NotAvailable && s.login.is_on() != s.setting {
        out.push_str(&format!(
            "  The setting says {}, but login start is {}. Run: alweice-hub config set autostart {}\n",
            on_off(s.setting),
            on_off(s.login.is_on()),
            on_off(s.setting)
        ));
    }
    if s.login.is_on()
        && s.linger == Some(false)
        && let Some(line) = autostart::linger_off_line(ctx)
    {
        out.push_str(&line);
        out.push('\n');
    }
    match &s.web {
        (true, Some(version)) => out.push_str(&format!("Web app: installed {version}\n")),
        (true, None) => out.push_str("Web app: installed\n"),
        (false, _) => out.push_str("Web app: not installed\n"),
    }
    if let Some(v) = &s.new_version {
        out.push_str(&format!(
            "New version {v} is available. Run: alweice-hub update\n"
        ));
    }
    out
}

pub fn status_json(s: &Status) -> serde_json::Value {
    json!({
        "version": s.version,
        "api": hub_client::API_VERSION,
        "running": s.running.is_some(),
        "pid": s.running.as_ref().map(|i| i.pid),
        "runningVersion": s.running.as_ref().map(|i| i.version.clone()),
        "port": s.port,
        "autostart": s.login.is_on(),
        "linger": s.linger,
        "webInstalled": s.web.0,
        "hubId": s.hub_id,
        "boundToSession": s.bound_to_session,
    })
}

pub fn status(ctx: &Ctx, as_json: bool) -> ExitCode {
    let config = match load_config(ctx) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let s = gather(ctx, &config);
    if as_json {
        println!("{}", status_json(&s));
    } else {
        print!("{}", status_text(ctx, &s));
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
