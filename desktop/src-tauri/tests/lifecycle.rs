//! The real desktop app, built with the test switches and laid out like an install folder by
//! `cargo xtask desktop-lifecycle` (which sets HUB_TEST_APP_DIR and runs these one at a time).
//! Every app gets a temporary HUB_DATA_DIR, an `alweice-hub-test-*` HUB_SERVICE_NAME,
//! HUB_UPDATE_CHECK=off and its own HUB_TEST_DEFAULT_PORT (78xx), so nothing reaches the user's
//! hub on 7800. Every process a test starts is killed by pid when the test ends.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hub_core::files::{self, DesktopFile};
use hub_platform::{DEFAULT_PORT, Platform};

const SERVICE_NAME: &str = "alweice-hub-test-s4-life";
/// HUB_TEST_* switches a test sets only on purpose.
const SWITCHES: &[&str] = &[
    "HUB_TEST_DEFAULT_PORT",
    "HUB_TEST_HANG_FILE",
    "HUB_TEST_PANIC_FILE",
    "HUB_TEST_IGNORE_QUIT",
    "HUB_TEST_VERSION",
    "HUB_TEST_NPM_URL",
];

fn app_dir() -> PathBuf {
    std::env::var_os("HUB_TEST_APP_DIR")
        .map(PathBuf::from)
        .expect("run through cargo xtask desktop-lifecycle, which sets HUB_TEST_APP_DIR")
}

fn app_exe() -> PathBuf {
    app_dir().join("Alweice Hub.exe")
}

#[allow(dead_code)]
fn cli_exe() -> PathBuf {
    app_dir().join("bin").join("alweice-hub.exe")
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn same_file(a: &Path, b: &Path) -> bool {
    canon(a) == canon(b)
}

/// Polls `f` every 100 ms until it holds or `limit` passes.
fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    loop {
        if f() {
            return true;
        }
        if started.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// One app's data folder, port and environment, and every process started for it.
struct Case {
    _root: tempfile::TempDir,
    data_dir: PathBuf,
    port: u16,
    env: Vec<(String, String)>,
    pids: Mutex<Vec<u32>>,
    platform: Platform,
}

impl Case {
    fn new(port: u16) -> Case {
        assert!(port > DEFAULT_PORT, "tests use 7801 and up");
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        Case {
            _root: root,
            data_dir,
            port,
            env: Vec::new(),
            pids: Mutex::new(Vec::new()),
            platform: Platform::native(),
        }
    }

    #[allow(dead_code)]
    fn with_env(mut self, name: &str, value: &str) -> Case {
        self.env.push((name.to_string(), value.to_string()));
        self
    }

    #[allow(dead_code)]
    fn root(&self) -> &Path {
        self._root.path()
    }

    fn command(&self, exe: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env("HUB_DATA_DIR", &self.data_dir)
            .env("HUB_SERVICE_NAME", SERVICE_NAME)
            .env("HUB_UPDATE_CHECK", "off")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for name in SWITCHES {
            cmd.env_remove(name);
        }
        cmd.env("HUB_TEST_DEFAULT_PORT", self.port.to_string());
        for (name, value) in &self.env {
            cmd.env(name, value);
        }
        cmd
    }

    fn track(&self, pid: u32) {
        self.pids.lock().unwrap().push(pid);
    }

    /// Starts the app; the pid is killed when the case ends.
    fn spawn(&self, args: &[&str]) -> Child {
        let child = self.command(&app_exe(), args).spawn().unwrap();
        self.track(child.id());
        child
    }

    fn start(&self, args: &[&str]) -> u32 {
        self.spawn(args).id()
    }

    /// Starts the app and waits until it has recorded itself.
    fn start_recorded(&self, args: &[&str]) -> u32 {
        let pid = self.start(args);
        assert!(
            wait_until(Duration::from_secs(10), || {
                self.record().is_some_and(|r| r.pid == Some(pid))
            }),
            "pid {pid} did not record itself; log:\n{}",
            self.log()
        );
        pid
    }

    fn record(&self) -> Option<DesktopFile> {
        files::read_desktop_file(&self.data_dir)
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.data_dir.join("logs").join("hub.log")).unwrap_or_default()
    }

    #[allow(dead_code)]
    fn log_count(&self, needle: &str) -> usize {
        self.log().matches(needle).count()
    }

    fn wait_log(&self, needle: &str, limit: Duration) -> bool {
        wait_until(limit, || self.log().contains(needle))
    }

    fn alive(&self, pid: u32) -> bool {
        self.platform.processes.is_alive(pid)
    }

    fn wait_gone(&self, pid: u32, limit: Duration) -> bool {
        wait_until(limit, || !self.alive(pid))
    }

    /// Running processes of the test build's `Alweice Hub.exe` (WebView2 runs as
    /// msedgewebview2.exe and is not counted).
    fn app_count(&self) -> usize {
        let exe = canon(&app_exe());
        self.platform
            .processes
            .exe_paths()
            .iter()
            .filter(|p| canon(p) == exe)
            .count()
    }

    fn is_app(&self, pid: u32) -> bool {
        self.platform
            .processes
            .exe_path(pid)
            .is_some_and(|p| same_file(&p, &app_exe()))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let mut pids = std::mem::take(&mut *self.pids.lock().unwrap_or_else(|e| e.into_inner()));
        // A watchdog restart starts a copy this test did not.
        if let Some(pid) = self.record().and_then(|r| r.pid)
            && self.is_app(pid)
        {
            pids.push(pid);
        }
        for pid in &pids {
            let _ = self.platform.processes.kill_force(*pid);
        }
        for pid in &pids {
            let _ = self.wait_gone(*pid, Duration::from_secs(5));
        }
    }
}

fn wait_exit(child: &mut Child, limit: Duration) -> bool {
    wait_until(limit, || matches!(child.try_wait(), Ok(Some(_))))
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn background_start() {
    let case = Case::new(7821);
    let pid = case.start(&["--background"]);
    let recorded = wait_until(Duration::from_secs(10), || {
        case.record().is_some_and(|r| r.pid == Some(pid))
    });
    assert!(recorded, "log:\n{}", case.log());
    let record = case.record().unwrap();
    assert!(same_file(Path::new(&record.app), &app_exe()), "{record:?}");
    assert!(!record.window_open);
    assert!(record.started_at.is_some());
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn second_instance_forwards() {
    let case = Case::new(7822);
    let first = case.start_recorded(&["--background"]);
    let mut second = case.spawn(&["--background"]);
    assert!(wait_exit(&mut second, Duration::from_secs(5)));
    assert!(case.wait_log(
        "desktop: second instance intent=background",
        Duration::from_secs(5)
    ));
    assert_eq!(case.app_count(), 1);
    assert_eq!(case.record().unwrap().pid, Some(first));
    assert!(case.alive(first));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn quit_intent() {
    let case = Case::new(7823);
    let first = case.start_recorded(&["--background"]);
    let mut quitter = case.spawn(&["--quit"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(20)));
    assert!(
        case.wait_gone(first, Duration::from_secs(20)),
        "log:\n{}",
        case.log()
    );
    let record = case.record().unwrap();
    assert_eq!(record.pid, None);
    assert_eq!(record.port, None);
    assert!(case.log().contains("desktop: quit"));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn quit_when_not_running() {
    let case = Case::new(7824);
    let mut quitter = case.spawn(&["--quit"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(5)));
    assert!(case.record().is_none());
    assert!(!files::desktop_file_path(&case.data_dir).exists());
    let log = case.log();
    assert!(
        log.contains("desktop: quit-not-running intent=quit"),
        "{log}"
    );
    assert!(!log.contains("desktop: started"), "{log}");
}

/// The copy started with `--after-pid` waits about 10 s before acting.
const AFTER_PID_LIMIT: Duration = Duration::from_secs(25);

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn after_pid_waits() {
    // The same app with the recorded start time: killed after the wait.
    {
        let old = Case::new(7825);
        let old_pid = old.start_recorded(&["--background"]);
        let started_at = old.record().unwrap().started_at.unwrap();
        let new = Case::new(7826);
        let after = format!("{old_pid}:{started_at}");
        let new_pid = new.start(&["--background", "--after-pid", &after]);
        std::thread::sleep(Duration::from_secs(5));
        assert!(old.alive(old_pid), "killed before the wait ended");
        assert!(new.record().is_none(), "recorded before the old copy ended");
        assert!(
            old.wait_gone(old_pid, AFTER_PID_LIMIT),
            "log:\n{}",
            new.log()
        );
        assert!(
            wait_until(AFTER_PID_LIMIT, || new
                .record()
                .is_some_and(|r| r.pid == Some(new_pid))),
            "log:\n{}",
            new.log()
        );
        assert!(new.log().contains(&format!("after-pid {old_pid} killed")));
    }

    // The same app, a start time an hour off: left alone.
    {
        let old = Case::new(7827);
        let old_pid = old.start_recorded(&["--background"]);
        let started = old.record().unwrap().started_at.unwrap();
        let shifted = hub_core::time::parse_time(&started).unwrap() + Duration::from_secs(3600);
        let after = format!("{old_pid}:{}", hub_core::time::format_time(shifted));
        let new = Case::new(7828);
        let mut child = new.spawn(&["--background", "--after-pid", &after]);
        let new_pid = child.id();
        let done = wait_until(AFTER_PID_LIMIT, || {
            matches!(child.try_wait(), Ok(Some(_)))
                || new.record().is_some_and(|r| r.pid == Some(new_pid))
        });
        assert!(done, "log:\n{}", new.log());
        assert!(old.alive(old_pid));
        assert!(
            new.log()
                .contains(&format!("after-pid {old_pid} still runs"))
        );
    }

    // Another program with its true start time: left alone, and the new copy starts.
    {
        let case = Case::new(7829);
        let mut ping = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        case.track(ping.id());
        let started = case.platform.processes.start_time(ping.id()).unwrap();
        let after = format!("{}:{}", ping.id(), hub_core::time::format_time(started));
        let new_pid = case.start(&["--background", "--after-pid", &after]);
        assert!(
            wait_until(AFTER_PID_LIMIT, || case
                .record()
                .is_some_and(|r| r.pid == Some(new_pid))),
            "log:\n{}",
            case.log()
        );
        assert!(matches!(ping.try_wait(), Ok(None)), "ping was killed");
        let _ = ping.kill();
        let _ = ping.wait();
    }
}
