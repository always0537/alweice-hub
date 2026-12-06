//! The desktop app's own `alweice-hub` (`<install folder>\bin\alweice-hub.exe`). It controls the
//! whole app through the app's single-instance hand-over (`--background`, `--quit`) and watches
//! `desktop.json` to see the result.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hub_core::files::{self, DesktopFile};
use hub_core::{PROBE_TIMEOUT, Probe, probe, time, version};
use hub_platform::{AutostartItem, AutostartState, DEFAULT_PORT, Platform};

use crate::args::{Command, UPDATE_CHECK_COMMAND, parse_args};
use crate::common::{log_path, url};
use crate::out::{err, err_raw, out, out_raw};
use crate::status::{StatusView, format_json};

/// The desktop app's file name, next to the `bin` folder this command lives in.
pub const APP_EXE: &str = "Alweice Hub.exe";
pub const LOGIN_FIRST: &str = "Alweice Hub runs as a desktop app. Log in to the desktop first.";
pub const AUTOSTART_MESSAGE: &str =
    "Start at login is managed by the installer for the desktop app.";

const START_LIMIT: Duration = Duration::from_secs(30);
const QUIT_LIMIT: Duration = Duration::from_secs(15);
const KILL_WAIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(500);
/// How far the OS's creation time may be from the recorded one and still be the same process.
const START_TOLERANCE: Duration = Duration::from_secs(10);

pub fn usage() -> String {
    format!(
        "Alweice Hub {}

Usage: alweice-hub <command>

  status [--json]   Is Alweice Hub running, and does it start at login
  start             Start Alweice Hub in the background
  stop              Quit Alweice Hub
  restart           Quit, then start
  run               Run only the core in the foreground (for debugging)
  version           Print the version
",
        version()
    )
}

/// `Some(<install folder>\Alweice Hub.exe)` when `exe` is `<install folder>\bin\<name>` and the
/// app is there. Only an install of the desktop app has that layout.
pub fn app_for(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let app = bin.parent()?.join(APP_EXE);
    app.is_file().then_some(app)
}

/// The port tried when `desktop.json` has none: 7800, or HUB_TEST_DEFAULT_PORT in test builds.
fn default_port() -> u16 {
    #[cfg(feature = "test-hooks")]
    if let Some(port) = crate::hooks::default_port() {
        return port;
    }
    DEFAULT_PORT
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn close_in_time(a: SystemTime, b: SystemTime) -> bool {
    a.duration_since(b).unwrap_or_else(|e| e.duration()) <= START_TOLERANCE
}

/// The OS created `pid` within 10 s of the time `record` gives for it.
pub(crate) fn started_as_recorded(platform: &Platform, pid: u32, record: &DesktopFile) -> bool {
    let Some(started) = record.started_at.as_deref().and_then(time::parse_time) else {
        return false;
    };
    platform
        .processes
        .start_time(pid)
        .is_some_and(|t| close_in_time(t, started))
}

/// The app is running: the recorded pid is alive, the OS created it within 10 s of the recorded
/// time, and it runs `app`. Anything else (another user's app, a reused pid) is not this app.
pub(crate) fn running_pid(
    platform: &Platform,
    record: Option<&DesktopFile>,
    app: &Path,
) -> Option<u32> {
    let record = record?;
    let pid = record.pid?;
    let started = time::parse_time(record.started_at.as_deref()?)?;
    let alive = platform.processes.is_alive(pid);
    let same_start = platform
        .processes
        .start_time(pid)
        .is_some_and(|t| close_in_time(t, started));
    let same_exe = platform
        .processes
        .exe_path(pid)
        .is_some_and(|p| canonical(&p) == canonical(app));
    (alive && same_start && same_exe).then_some(pid)
}

pub(crate) fn is_same_app(platform: &Platform, pid: u32, record: &DesktopFile, app: &Path) -> bool {
    running_pid(platform, Some(record), app) == Some(pid)
}

struct Desktop<'a> {
    platform: &'a Platform,
    data_dir: &'a Path,
    app: &'a Path,
    /// `--port`, for tests only.
    port: Option<u16>,
}

impl Desktop<'_> {
    fn record(&self) -> Option<DesktopFile> {
        files::read_desktop_file(self.data_dir)
    }

    fn port(&self) -> u16 {
        self.port
            .or_else(|| self.record().and_then(|r| r.port))
            .unwrap_or_else(default_port)
    }

    fn log(&self) -> PathBuf {
        log_path(self.platform, self.data_dir)
    }

    fn login_first(&self) -> String {
        format!("{LOGIN_FIRST}\nLog: {}", self.log().display())
    }

    async fn status(&self, json: bool) -> i32 {
        let record = self.record();
        let running = running_pid(self.platform, record.as_ref(), self.app).is_some();
        let port = self.port();
        let answer = probe(self.platform, port, PROBE_TIMEOUT, self.data_dir).await;
        let autostart = self.platform.autostart.query(AutostartItem::Desktop).ok();
        if json {
            let view = StatusView {
                version: version().to_string(),
                port,
                probe: answer,
                autostart: autostart.unwrap_or(AutostartState::Unavailable),
                mechanism: "desktop".to_string(),
                linger: None,
                data_dir: self.data_dir.to_path_buf(),
                log: self.log(),
                update: None,
                desktop_running: Some(running),
            };
            out(&format_json(&view));
            return 0;
        }
        let core = match &answer {
            Probe::Running(info) => format!(
                "yes, core {}, pid {}, {}",
                info.version,
                info.pid,
                url(port)
            ),
            Probe::Stopped => "no".to_string(),
            Probe::Foreign(_) => format!("no, port {port} is used by another program"),
        };
        let at_login = match autostart {
            Some(AutostartState::Registered { .. }) => "yes",
            Some(AutostartState::NotRegistered) => "no",
            Some(AutostartState::Unavailable) | None => "unknown",
        };
        out(&[
            format!("Alweice Hub {} (desktop app)", version()),
            format!(
                "App:       {}",
                if running { "running" } else { "not running" }
            ),
            format!("Core:      {core}"),
            format!("At login:  {at_login}"),
            format!("Data:      {}", self.data_dir.display()),
            format!("Log:       {}", self.log().display()),
        ]
        .join("\n"));
        0
    }

    async fn start(&self) -> i32 {
        if !self.platform.session.has_interactive_desktop() {
            err(&self.login_first());
            return 1;
        }
        let began = Instant::now();
        let mut args = vec!["--background".to_string()];
        if let Some(port) = self.port {
            args.push("--port".to_string());
            args.push(port.to_string());
        }
        // A copy already running gets this through its single-instance lock and does nothing.
        if let Err(e) = self.platform.processes.spawn_detached(self.app, &args) {
            hub_core::log::write_in(
                self.data_dir,
                "cli",
                &format!("cannot start {}: {e}", self.app.display()),
            );
        }
        loop {
            // The port the app's core got may differ from the one it tried first. A port left from
            // an earlier run, or another hub on it, counts only when the core answering is the
            // running app itself (the core runs in the app's process).
            let record = self.record();
            let app_pid = running_pid(self.platform, record.as_ref(), self.app);
            if let Some(port) = record.and_then(|r| r.port)
                && app_pid.is_some()
                && let Probe::Running(info) =
                    probe(self.platform, port, PROBE_TIMEOUT, self.data_dir).await
                && Some(info.pid) == app_pid
            {
                out(&format!("Running: {}", url(port)));
                return 0;
            }
            if began.elapsed() >= START_LIMIT {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
        err(&format!(
            "Alweice Hub did not start within {} seconds.\n{}",
            START_LIMIT.as_secs(),
            self.login_first()
        ));
        1
    }

    async fn wait_gone(&self, pid: u32, limit: Duration) -> bool {
        let began = Instant::now();
        loop {
            if !self.platform.processes.is_alive(pid) {
                return true;
            }
            if began.elapsed() >= limit {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn stop(&self) -> i32 {
        let Some(record) = self.record() else {
            out("Not running.");
            return 0;
        };
        let Some(pid) = running_pid(self.platform, Some(&record), self.app) else {
            out("Not running.");
            return 0;
        };
        if let Err(e) = self
            .platform
            .processes
            .spawn_detached(self.app, &["--quit".to_string()])
        {
            hub_core::log::write_in(
                self.data_dir,
                "cli",
                &format!("cannot start {} --quit: {e}", self.app.display()),
            );
        }
        if self.wait_gone(pid, QUIT_LIMIT).await
            || !is_same_app(self.platform, pid, &record, self.app)
        {
            out("Stopped.");
            return 0;
        }
        if self.platform.processes.kill_force(pid).is_ok() && self.wait_gone(pid, KILL_WAIT).await {
            out("Stopped (forced).");
            return 0;
        }
        err(&format!(
            "Alweice Hub did not quit. See {}",
            self.log().display()
        ));
        1
    }
}

/// The desktop app's `alweice-hub`; returns the exit code.
pub async fn main(argv: &[String], platform: Arc<Platform>, app: &Path) -> i32 {
    match argv.first().map(String::as_str) {
        Some(UPDATE_CHECK_COMMAND) => {
            err_raw(&format!(
                "Unknown command {UPDATE_CHECK_COMMAND}\n\n{}",
                usage()
            ));
            return 1;
        }
        Some("autostart") => {
            err(AUTOSTART_MESSAGE);
            return 1;
        }
        _ => {}
    }
    let args = match parse_args(argv) {
        Ok(args) => args,
        Err(message) => {
            err_raw(&format!("{message}\n\n{}", usage()));
            return 1;
        }
    };
    let port = argv.iter().any(|a| a == "--port").then_some(args.port);
    let data_dir = match (args.command, hub_core::paths::data_dir(&platform)) {
        (Command::Help | Command::Version, _) => PathBuf::new(),
        (_, Ok(dir)) => dir,
        (_, Err(e)) => {
            err(&format!("Cannot find the data folder: {e}"));
            return 1;
        }
    };
    let desktop = Desktop {
        platform: &platform,
        data_dir: &data_dir,
        app,
        port,
    };
    match args.command {
        Command::Help => {
            out_raw(&usage());
            0
        }
        Command::Version => {
            out(version());
            0
        }
        Command::Status => desktop.status(args.json).await,
        Command::Start => desktop.start().await,
        Command::Stop => desktop.stop().await,
        Command::Restart => {
            let code = desktop.stop().await;
            if code != 0 {
                return code;
            }
            desktop.start().await
        }
        Command::Run => {
            let port = port.unwrap_or_else(default_port);
            crate::run::run(platform.clone(), data_dir.clone(), port, false).await
        }
        // Handled above; parse_args only returns these for the npm copy's arguments.
        Command::Autostart(_) | Command::UpdateCheck => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;

    #[test]
    fn app_is_found_only_next_to_bin() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let cli = bin.join("alweice-hub.exe");
        assert_eq!(app_for(&cli), None);
        std::fs::write(dir.path().join(APP_EXE), b"").unwrap();
        assert_eq!(app_for(&cli), Some(dir.path().join(APP_EXE)));
        assert_eq!(app_for(&dir.path().join("alweice-hub.exe")), None);
        let other = dir.path().join("lib").join("alweice-hub.exe");
        assert_eq!(app_for(&other), None);
    }

    fn record(pid: u32, started: SystemTime, app: &Path) -> DesktopFile {
        DesktopFile {
            app: app.to_string_lossy().into_owned(),
            pid: Some(pid),
            started_at: Some(time::format_time(started)),
            port: Some(7801),
            window_open: false,
        }
    }

    #[test]
    fn running_needs_pid_start_time_and_executable() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(APP_EXE);
        std::fs::write(&app, b"").unwrap();
        let state = FakeState::new(dir.path().join("home"));
        let platform = Platform::fake(state.clone());
        let t = SystemTime::now();
        assert_eq!(
            running_pid(&platform, Some(&record(42, t, &app)), &app),
            None
        );
        state.add_process(42, app.clone(), t);
        assert_eq!(
            running_pid(&platform, Some(&record(42, t, &app)), &app),
            Some(42)
        );
        let late = t + Duration::from_secs(60);
        assert_eq!(
            running_pid(&platform, Some(&record(42, late, &app)), &app),
            None
        );
        state.add_process(43, dir.path().join("ping.exe"), t);
        assert_eq!(
            running_pid(&platform, Some(&record(43, t, &app)), &app),
            None
        );
        let mut no_pid = record(42, t, &app);
        no_pid.pid = None;
        assert_eq!(running_pid(&platform, Some(&no_pid), &app), None);
        assert_eq!(running_pid(&platform, None, &app), None);
    }

    #[test]
    fn usage_lists_no_autostart() {
        let u = usage();
        assert!(u.starts_with("Alweice Hub 0.2.0\n\nUsage: alweice-hub <command>\n"));
        assert!(!u.contains("autostart"));
        assert!(!u.contains("_update-check"));
    }
}
