//! `_installer <command>`: what the Windows installer runs from `bin\alweice-hub.exe` before
//! and after it replaces the files, when it fails, and before it uninstalls. `check-npm` runs
//! from a temporary copy in any mode; the other commands only from an install of the desktop app.
//!
//! `stop`, `resume`, `desktop.json` and the `AlweiceHubDesktop` login item are called across
//! versions (a new installer runs the installed `stop`, a failed install runs whichever `resume`
//! is in the folder): their names, arguments and exit codes only ever gain things.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_core::files::{self, DesktopFile};
use hub_core::{Probe, log, paths, probe};
use hub_platform::{AutostartItem, AutostartState, Platform};

use crate::common::log_path;
use crate::desktop_mode::{is_same_app, running_pid, started_as_recorded};
use crate::out::{err, out};

pub const INSTALLER_COMMAND: &str = "_installer";
const SCOPE: &str = "installer";
pub const DID_NOT_START: &str = "Alweice Hub did not start.";
const PORT_ERROR: &str = "--port needs a number from 1 to 65535";

/// How long each wait lasts; tests use short ones.
pub struct Timing {
    pub quit_limit: Duration,
    pub kill_wait: Duration,
    pub start_limit: Duration,
    pub poll: Duration,
    pub probe_timeout: Duration,
}

impl Timing {
    pub const REAL: Timing = Timing {
        quit_limit: Duration::from_secs(15),
        kill_wait: Duration::from_secs(3),
        start_limit: Duration::from_secs(30),
        poll: Duration::from_millis(500),
        probe_timeout: Duration::from_secs(2),
    };
}

/// What a command printed and its exit code; `main` prints it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
}

impl Outcome {
    fn out(code: i32, line: impl Into<String>) -> Outcome {
        Outcome {
            code,
            stdout: vec![line.into()],
            stderr: Vec::new(),
        }
    }

    fn err(code: i32, line: impl Into<String>) -> Outcome {
        Outcome {
            code,
            stdout: Vec::new(),
            stderr: vec![line.into()],
        }
    }
}

/// Runs `_installer <argv>` and prints what it reports; returns the exit code.
pub async fn main(argv: &[String], platform: &Platform, app: Option<&Path>) -> i32 {
    let outcome = run(argv, platform, app, &Timing::REAL).await;
    for line in &outcome.stdout {
        out(line);
    }
    for line in &outcome.stderr {
        err(line);
    }
    outcome.code
}

/// `app`: `<install folder>\Alweice Hub.exe` when this runs from an install of the desktop app.
pub async fn run(argv: &[String], platform: &Platform, app: Option<&Path>, t: &Timing) -> Outcome {
    let Some((command, rest)) = argv.split_first() else {
        return Outcome::err(1, "Usage: alweice-hub _installer <command>");
    };
    // Before anything that reads or writes the data folder: it runs before a fresh install and
    // must leave nothing behind.
    if command == "check-npm" {
        return check_npm(platform, rest);
    }
    if !["stop", "post-install", "resume", "uninstall"].contains(&command.as_str()) {
        return Outcome::err(1, format!("Unknown command {INSTALLER_COMMAND} {command}"));
    }
    let Some(app) = app else {
        return Outcome::err(
            1,
            format!("{INSTALLER_COMMAND} {command} only runs from the desktop app's installation."),
        );
    };
    let data_dir = match paths::data_dir(platform) {
        Ok(dir) => dir,
        Err(e) if command == "uninstall" => return uninstall_without_data(platform, app, &e),
        Err(e) => return Outcome::out(1, format!("Cannot find the data folder: {e}")),
    };
    let installer = Installer {
        platform,
        data_dir: &data_dir,
        app,
        t,
    };
    installer.log(
        &std::iter::once(command.as_str())
            .chain(rest.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let outcome = match command.as_str() {
        "stop" => match rest {
            [] => installer.stop().await,
            [a, ..] => installer.fail(&format!("Unexpected argument {a}")),
        },
        "post-install" => match parse(rest, true) {
            Ok((fresh, port)) => installer.post_install(fresh, port).await,
            // On an update the app is already stopped, and the installer will not resume it.
            Err(message) if !rest.iter().any(|a| a == "--fresh") => {
                let back = installer.resume(None).await;
                installer.log(back.stdout.last().map_or("", String::as_str));
                installer.fail(&message)
            }
            Err(message) => installer.fail(&message),
        },
        "resume" => match parse(rest, false) {
            Ok((_, port)) => installer.resume(port).await,
            Err(message) => installer.fail(&message),
        },
        _ => match rest {
            [] => installer.uninstall().await,
            [a, ..] => installer.fail(&format!("Unexpected argument {a}")),
        },
    };
    installer.log(&format!("{command} exit {}", outcome.code));
    outcome
}

/// `uninstall` when the data folder is unknown: what does not need it (no log, no desktop.json)
/// still goes. Always 0.
fn uninstall_without_data(
    platform: &Platform,
    app: &Path,
    e: &hub_platform::PlatformError,
) -> Outcome {
    let mut lines = vec![format!("Cannot find the data folder: {e}")];
    if let Err(e) = platform.autostart.unregister(AutostartItem::Desktop) {
        lines.push(format!("Cannot remove the login item: {e}"));
    }
    let bin = app.parent().unwrap_or(Path::new("")).join("bin");
    if let Err(e) = platform.path_env.remove_user_path(&bin) {
        lines.push(format!("Cannot remove {} from PATH: {e}", bin.display()));
    }
    lines.push("Removed.".to_string());
    Outcome {
        code: 0,
        stdout: lines,
        stderr: Vec::new(),
    }
}

/// Exit code 3 and the path when another `alweice-hub` is on PATH outside `--exclude`.
fn check_npm(platform: &Platform, rest: &[String]) -> Outcome {
    let dir = match rest {
        [flag, dir] if flag == "--exclude" => PathBuf::from(dir),
        _ => {
            return Outcome::err(
                1,
                format!("Usage: alweice-hub {INSTALLER_COMMAND} check-npm --exclude <dir>"),
            );
        }
    };
    match platform.path_env.find_other_cli(&[dir]) {
        Ok(Some(found)) => Outcome::out(3, found.display().to_string()),
        Ok(None) => Outcome::default(),
        Err(e) => Outcome::err(1, format!("Cannot read PATH: {e}")),
    }
}

fn parse_port(value: Option<&String>) -> Result<u16, String> {
    let value = value.ok_or(PORT_ERROR)?;
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PORT_ERROR.to_string());
    }
    match value.parse::<u32>() {
        Ok(n) if (1..=65535).contains(&n) => Ok(n as u16),
        _ => Err(PORT_ERROR.to_string()),
    }
}

/// `[--fresh] [--port <n>]`; `--fresh` only when `allow_fresh`.
fn parse(rest: &[String], allow_fresh: bool) -> Result<(bool, Option<u16>), String> {
    let mut fresh = false;
    let mut port = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--fresh" if allow_fresh => fresh = true,
            "--port" => {
                i += 1;
                port = Some(parse_port(rest.get(i))?);
            }
            other => return Err(format!("Unexpected argument {other}")),
        }
        i += 1;
    }
    Ok((fresh, port))
}

/// The `<n>` of a `"--port", "<n>"` pair in a login item's argv. Not `AutostartState`'s `port`,
/// which is 7800 when there is no pair.
fn port_in_argv(argv: &[String]) -> Option<u16> {
    argv.windows(2)
        .find(|pair| pair[0] == "--port")
        .and_then(|pair| parse_port(Some(&pair[1])).ok())
}

struct Installer<'a> {
    platform: &'a Platform,
    data_dir: &'a Path,
    app: &'a Path,
    t: &'a Timing,
}

impl Installer<'_> {
    fn log(&self, line: &str) {
        log::write_in(self.data_dir, SCOPE, line);
    }

    /// Exit code 1; the last line printed (and logged) is `reason` and where the log is.
    fn fail(&self, reason: &str) -> Outcome {
        let line = format!(
            "{reason} See {}",
            log_path(self.platform, self.data_dir).display()
        );
        self.log(&line);
        Outcome::out(1, line)
    }

    fn install_bin(&self) -> PathBuf {
        let folder = self.app.parent().unwrap_or(Path::new(""));
        folder.join("bin")
    }

    fn desktop_entry(&self) -> Option<Vec<String>> {
        match self.platform.autostart.query(AutostartItem::Desktop) {
            Ok(AutostartState::Registered { argv, .. }) => Some(argv),
            Ok(_) => None,
            Err(e) => {
                self.log(&format!("cannot read the login item: {e}"));
                None
            }
        }
    }

    /// `port`, or else the one the login item carries.
    fn port_or_entry(&self, port: Option<u16>) -> Option<u16> {
        port.or_else(|| self.desktop_entry().as_deref().and_then(port_in_argv))
    }

    /// Gone: not alive, or alive with another creation time (the pid was reused). Judged on the
    /// record read before asking it to quit; the app rewrites `desktop.json` as it goes.
    fn gone(&self, pid: u32, record: &DesktopFile) -> bool {
        !self.platform.processes.is_alive(pid) || !started_as_recorded(self.platform, pid, record)
    }

    async fn wait_gone(&self, pid: u32, record: &DesktopFile, limit: Duration) -> bool {
        let began = Instant::now();
        loop {
            if self.gone(pid, record) {
                return true;
            }
            if began.elapsed() >= limit {
                return false;
            }
            tokio::time::sleep(self.t.poll).await;
        }
    }

    /// Asks the running app (`pid`, as `record` says) to quit with `flag`; forces it only while
    /// it is still verifiably the app.
    async fn quit(
        &self,
        pid: u32,
        record: &DesktopFile,
        flag: &str,
    ) -> Result<&'static str, String> {
        if let Err(e) = self
            .platform
            .processes
            .spawn_detached(self.app, &[flag.to_string()])
        {
            self.log(&format!("cannot start {} {flag}: {e}", self.app.display()));
        }
        if self.wait_gone(pid, record, self.t.quit_limit).await {
            return Ok("Stopped.");
        }
        if !is_same_app(self.platform, pid, record, self.app) {
            return Err(format!(
                "process {pid} did not quit and is no longer verifiably the app; not forcing it"
            ));
        }
        if let Err(e) = self.platform.processes.kill_force(pid) {
            return Err(format!("cannot force process {pid} to quit: {e}"));
        }
        if self.wait_gone(pid, record, self.t.kill_wait).await {
            Ok("Stopped (forced).")
        } else {
            Err(format!("process {pid} is still running after being forced"))
        }
    }

    /// Ends the app before the files are replaced. `--quit-for-update` keeps `desktop.json.pid`,
    /// which tells `post-install`/`resume` it was running.
    async fn stop(&self) -> Outcome {
        let record = files::read_desktop_file(self.data_dir);
        let (Some(pid), Some(record)) = (
            running_pid(self.platform, record.as_ref(), self.app),
            record.as_ref(),
        ) else {
            return Outcome::out(0, "Not running.");
        };
        match self.quit(pid, record, "--quit-for-update").await {
            Ok(message) => Outcome::out(0, message),
            Err(reason) => {
                self.log(&reason);
                self.fail("Alweice Hub did not quit.")
            }
        }
    }

    async fn post_install(&self, fresh: bool, port: Option<u16>) -> Outcome {
        let port = self.port_or_entry(port);
        let mut argv = vec![
            self.app.to_string_lossy().into_owned(),
            "--background".to_string(),
        ];
        if let Some(port) = port {
            argv.extend(["--port".to_string(), port.to_string()]);
        }
        let bin = self.install_bin();
        let setup = match self
            .platform
            .autostart
            .register(AutostartItem::Desktop, &argv)
        {
            Err(e) => Err(format!("Cannot register the login item: {e}.")),
            Ok(()) => self
                .platform
                .path_env
                .add_user_path(&bin)
                .map_err(|e| format!("Cannot add {} to PATH: {e}.", bin.display())),
        };
        if let Err(reason) = setup {
            // The installer reports the failure and will not resume; an app this update stopped
            // still comes back.
            if !fresh {
                let back = self.bring_back(port).await;
                self.log(back.stdout.last().map_or("", String::as_str));
            }
            return self.fail(&reason);
        }
        if fresh {
            // A leftover desktop.json does not matter: a fresh install always starts in the
            // background, and the finish page's Launch opens the window.
            self.launch("--background", port).await
        } else {
            self.bring_back(port).await
        }
    }

    async fn resume(&self, port: Option<u16>) -> Outcome {
        let port = self.port_or_entry(port);
        self.bring_back(port).await
    }

    /// Starts the app again when it was running before the installer ended it: `desktop.json`
    /// has a pid, and that process is gone (or the pid now belongs to another process).
    async fn bring_back(&self, port: Option<u16>) -> Outcome {
        let record = files::read_desktop_file(self.data_dir);
        let Some((pid, record)) = record.as_ref().and_then(|r| r.pid.map(|pid| (pid, r))) else {
            return Outcome::out(0, "Alweice Hub was not running; it stays stopped.");
        };
        if !self.gone(pid, record) {
            return Outcome::out(0, "Alweice Hub is running.");
        }
        self.launch("--resume", port).await
    }

    async fn launch(&self, flag: &str, port: Option<u16>) -> Outcome {
        let mut args = vec![flag.to_string()];
        if let Some(port) = port {
            args.extend(["--port".to_string(), port.to_string()]);
        }
        // Detached with only NUL handles: the installer reads this command's output through a
        // pipe and would otherwise wait until the app exits.
        let pid = match self.platform.processes.spawn_detached(self.app, &args) {
            Ok(pid) => pid,
            Err(e) => {
                self.log(&format!("cannot start {}: {e}", self.app.display()));
                return self.fail(DID_NOT_START);
            }
        };
        if self.wait_core(pid).await {
            Outcome::out(0, "Alweice Hub is running.")
        } else {
            self.fail(DID_NOT_START)
        }
    }

    /// Until `desktop.json` records `pid` with a port and the core there answers.
    async fn wait_core(&self, pid: u32) -> bool {
        let began = Instant::now();
        loop {
            if let Some(record) = files::read_desktop_file(self.data_dir)
                && record.pid == Some(pid)
                && let Some(port) = record.port
                && let Probe::Running(_) =
                    probe(self.platform, port, self.t.probe_timeout, self.data_dir).await
            {
                return true;
            }
            if began.elapsed() >= self.t.start_limit {
                return false;
            }
            tokio::time::sleep(self.t.poll).await;
        }
    }

    /// Every step runs even when an earlier one failed; failures go to the log. Always 0.
    async fn uninstall(&self) -> Outcome {
        let record = files::read_desktop_file(self.data_dir);
        if let (Some(pid), Some(record)) = (
            running_pid(self.platform, record.as_ref(), self.app),
            record.as_ref(),
        ) && let Err(reason) = self.quit(pid, record, "--quit").await
        {
            self.log(&reason);
        }
        if let Err(e) = self.platform.autostart.unregister(AutostartItem::Desktop) {
            self.log(&format!("cannot remove the login item: {e}"));
        }
        let bin = self.install_bin();
        if let Err(e) = self.platform.path_env.remove_user_path(&bin) {
            self.log(&format!("cannot remove {} from PATH: {e}", bin.display()));
        }
        match files::remove_desktop_file(self.data_dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.log(&format!("cannot delete desktop.json: {e}")),
        }
        Outcome::out(0, "Removed.")
    }
}

#[cfg(test)]
mod tests;
