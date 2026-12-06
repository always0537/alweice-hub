//! The real desktop app, built with the test switches and laid out like an install folder by
//! `cargo xtask desktop-lifecycle` (which sets HUB_TEST_APP_DIR and runs these one at a time).
//! Every app gets a temporary HUB_DATA_DIR, an `alweice-hub-test-*` HUB_SERVICE_NAME,
//! HUB_UPDATE_CHECK=off and its own HUB_TEST_DEFAULT_PORT (78xx), so nothing reaches the user's
//! hub on 7800. Every process a test starts is killed by pid when the test ends.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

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
    /// With the start time the OS gave each one, so a pid reused since is never killed.
    pids: Mutex<Vec<(u32, Option<SystemTime>)>>,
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

    fn with_env(mut self, name: &str, value: &str) -> Case {
        self.env.push((name.to_string(), value.to_string()));
        self
    }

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
        let started = self.platform.processes.start_time(pid);
        self.pids.lock().unwrap().push((pid, started));
    }

    /// Runs the desktop app's `alweice-hub` and waits for it.
    fn cli(&self, args: &[&str]) -> std::process::Output {
        self.command(&cli_exe(), args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap()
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

    /// Nobody listens on 127.0.0.1:<port>.
    fn refused(&self, port: u16) -> bool {
        assert_ne!(port, DEFAULT_PORT, "never the user's hub");
        matches!(
            self.platform.net.connect_loopback(port, Duration::from_secs(2)),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused
        )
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
        let tracked = std::mem::take(&mut *self.pids.lock().unwrap_or_else(|e| e.into_inner()));
        // Only processes that are still the ones this test started.
        let mut pids: Vec<u32> = tracked
            .into_iter()
            .filter(|(pid, started)| {
                started.is_some() && self.platform.processes.start_time(*pid) == *started
            })
            .map(|(pid, _)| pid)
            .collect();
        // A watchdog restart starts a copy this test did not; desktop.json names it.
        if let Some(record) = self.record()
            && let Some(pid) = record.pid
            && self.is_app(pid)
            && record
                .started_at
                .as_deref()
                .and_then(hub_core::time::parse_time)
                .is_some_and(|t| self.platform.processes.start_time(pid) == Some(t))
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

/// GET /api/hub on 127.0.0.1:<port> with a short timeout; `None` when nothing answers.
fn api_hub(port: u16) -> Option<(u16, serde_json::Value)> {
    http(port, "GET", "/api/hub", &[])
}

fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> Option<(u16, serde_json::Value)> {
    use std::io::{Read, Write};
    assert_ne!(port, DEFAULT_PORT, "never the user's hub");
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: 0\r\n"
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).ok()?;
    let mut text = String::new();
    s.read_to_string(&mut text).ok()?;
    let code = text.split_whitespace().nth(1)?.parse().ok()?;
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    Some((
        code,
        serde_json::from_str(body).unwrap_or(serde_json::Value::Null),
    ))
}

/// Waits until `desktop.json` records a port, and returns it.
fn wait_port(case: &Case, limit: Duration) -> Option<u16> {
    let mut port = None;
    wait_until(limit, || {
        port = case.record().and_then(|r| r.port);
        port.is_some()
    });
    port
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn core_in_process() {
    let case = Case::new(7831);
    let pid = case.start_recorded(&["--background"]);
    assert_eq!(
        wait_port(&case, Duration::from_secs(10)),
        Some(7831),
        "log:\n{}",
        case.log()
    );
    let (code, body) = api_hub(7831).expect("the core did not answer");
    assert_eq!(code, 200);
    assert!(
        same_file(Path::new(body["execPath"].as_str().unwrap()), &app_exe()),
        "{body}"
    );
    assert_eq!(body["pid"], pid);
    assert_eq!(body["dataDir"], case.data_dir.to_string_lossy().as_ref());
    assert_eq!(case.app_count(), 1);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn http_cannot_quit() {
    let case = Case::new(7832);
    let pid = case.start_recorded(&["--background"]);
    assert_eq!(wait_port(&case, Duration::from_secs(10)), Some(7832));
    let (code, _) = http(
        7832,
        "POST",
        "/api/hub/stop",
        &[("x-alweice-hub-stop", "1")],
    )
    .unwrap();
    assert_eq!(code, 404);
    std::thread::sleep(Duration::from_secs(5));
    assert!(case.alive(pid));
    assert_eq!(api_hub(7832).unwrap().0, 200);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn killed_means_no_core() {
    let case = Case::new(7833);
    let pid = case.start_recorded(&["--background"]);
    assert_eq!(wait_port(&case, Duration::from_secs(10)), Some(7833));
    case.platform.processes.kill_force(pid).unwrap();
    assert!(wait_until(Duration::from_secs(5), || case.refused(7833)));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn port_taken_switches() {
    let case = Case::new(7834);
    let listener = std::net::TcpListener::bind("127.0.0.1:7834").unwrap();
    let pid = case.start_recorded(&["--background"]);
    let port = wait_port(&case, Duration::from_secs(15)).expect("no port recorded");
    assert_ne!(port, 7834);
    assert!(wait_until(Duration::from_secs(10), || api_hub(port)
        .is_some_and(|(c, _)| c == 200)));
    let mut quitter = case.spawn(&["--quit"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(20)));
    assert!(case.wait_gone(pid, Duration::from_secs(20)));
    drop(listener);
    case.start_recorded(&["--background"]);
    assert_eq!(
        wait_port(&case, Duration::from_secs(10)),
        Some(7834),
        "log:\n{}",
        case.log()
    );
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn explicit_port_taken_retries() {
    let case = Case::new(7835);
    let listener = std::net::TcpListener::bind("127.0.0.1:7836").unwrap();
    let pid = case.start(&["--background", "--port", "7836"]);
    assert!(
        case.wait_log("desktop: state stopped", Duration::from_secs(10)),
        "log:\n{}",
        case.log()
    );
    assert!(
        case.wait_log("desktop: state startFailed", Duration::from_secs(15)),
        "log:\n{}",
        case.log()
    );
    assert!(case.alive(pid));
    drop(listener);
    assert!(
        case.wait_log("desktop: state running", Duration::from_secs(35)),
        "log:\n{}",
        case.log()
    );
    assert_eq!(api_hub(7836).unwrap().0, 200);
}

/// Posts WM_CLOSE to every visible top-level window of `pid` titled "Alweice Hub", as the close
/// button would. Returns how many it found.
fn close_window(pid: u32) -> usize {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
        WM_CLOSE,
    };
    use windows::core::BOOL;

    struct Search {
        pid: u32,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Search passed to EnumWindows below, alive for the call.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut owner = 0u32;
        // SAFETY: plain Win32 queries on a window handle EnumWindows gave us.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == search.pid && IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 64];
                let n = GetWindowTextW(hwnd, &mut buf);
                if String::from_utf16_lossy(&buf[..n as usize]) == "Alweice Hub" {
                    search.found.push(hwnd);
                }
            }
        }
        true.into()
    }
    let mut search = Search {
        pid,
        found: Vec::new(),
    };
    // SAFETY: the callback only touches `search`, which outlives the call.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
        for hwnd in &search.found {
            let _ = PostMessageW(Some(*hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    search.found.len()
}

/// The first window on a fresh CI runner waited this long for WebView2 to start (measured over
/// 10 s).
const WINDOW_LIMIT: Duration = Duration::from_secs(30);

fn wait_window_open(case: &Case, open: bool) -> bool {
    wait_until(WINDOW_LIMIT, || {
        case.record().is_some_and(|r| r.window_open == open)
    })
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn normal_opens_window() {
    let case = Case::new(7841);
    case.start_recorded(&[]);
    assert!(wait_window_open(&case, true), "log:\n{}", case.log());
    assert!(case.wait_log("desktop: window opened", Duration::from_secs(5)));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn normal_when_background_shows() {
    let case = Case::new(7842);
    case.start_recorded(&["--background"]);
    let mut second = case.spawn(&[]);
    assert!(wait_exit(&mut second, Duration::from_secs(5)));
    assert!(wait_window_open(&case, true), "log:\n{}", case.log());
    assert_eq!(case.app_count(), 1);
    let mut third = case.spawn(&[]);
    assert!(wait_exit(&mut third, Duration::from_secs(5)));
    assert!(
        case.wait_log("desktop: window shown", Duration::from_secs(5)),
        "log:\n{}",
        case.log()
    );
    assert_eq!(case.log_count("desktop: window opened"), 1);
    assert_eq!(case.app_count(), 1);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn background_when_running_changes_nothing() {
    let case = Case::new(7843);
    case.start_recorded(&[]);
    assert!(
        case.wait_log("desktop: window opened", WINDOW_LIMIT),
        "log:
{}",
        case.log()
    );
    let mut second = case.spawn(&["--background"]);
    assert!(wait_exit(&mut second, Duration::from_secs(5)));
    assert!(case.wait_log(
        "desktop: second instance intent=background",
        Duration::from_secs(5)
    ));
    std::thread::sleep(Duration::from_secs(2));
    assert!(case.record().unwrap().window_open);
    assert_eq!(case.log_count("desktop: window"), 1, "log:\n{}", case.log());
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn close_returns_to_background() {
    let case = Case::new(7844);
    let pid = case.start_recorded(&[]);
    assert!(
        case.wait_log("desktop: window opened", WINDOW_LIMIT),
        "log:
{}",
        case.log()
    );
    assert!(
        wait_until(Duration::from_secs(10), || close_window(pid) > 0),
        "no window found"
    );
    assert!(
        wait_until(Duration::from_secs(5), || {
            case.record().is_some_and(|r| !r.window_open)
        }),
        "log:\n{}",
        case.log()
    );
    assert!(case.log().contains("desktop: window closed"));
    std::thread::sleep(Duration::from_secs(1));
    assert!(case.alive(pid));
    assert_eq!(api_hub(7844).unwrap().0, 200);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn quit_from_full_open() {
    let case = Case::new(7845);
    let pid = case.start_recorded(&[]);
    assert!(
        case.wait_log("desktop: window opened", WINDOW_LIMIT),
        "log:
{}",
        case.log()
    );
    assert_eq!(wait_port(&case, Duration::from_secs(10)), Some(7845));
    let mut quitter = case.spawn(&["--quit"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(20)));
    assert!(
        case.wait_gone(pid, Duration::from_secs(20)),
        "log:\n{}",
        case.log()
    );
    assert!(wait_until(Duration::from_secs(5), || case.refused(7845)));
    let record = case.record().unwrap();
    assert_eq!(record.pid, None);
    assert_eq!(record.port, None);
    assert!(record.window_open);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn quit_for_update_keeps_pid() {
    let case = Case::new(7846);
    let pid = case.start_recorded(&["--background"]);
    let mut quitter = case.spawn(&["--quit-for-update"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(20)));
    assert!(
        case.wait_gone(pid, Duration::from_secs(20)),
        "log:\n{}",
        case.log()
    );
    let record = case.record().unwrap();
    assert_eq!(record.pid, Some(pid));
    assert!(!record.window_open);
}

fn write_record(case: &Case, window_open: bool) {
    files::write_desktop_file(
        &case.data_dir,
        &DesktopFile {
            app: app_exe().to_string_lossy().into_owned(),
            pid: None,
            started_at: None,
            port: None,
            window_open,
        },
    )
    .unwrap();
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn resume_restores_window() {
    let open = Case::new(7847);
    write_record(&open, true);
    open.start_recorded(&["--resume"]);
    assert!(
        open.wait_log("desktop: window opened", WINDOW_LIMIT),
        "log:\n{}",
        open.log()
    );
    assert!(open.record().unwrap().window_open);
    drop(open);

    let closed = Case::new(7848);
    write_record(&closed, false);
    closed.start_recorded(&["--resume"]);
    assert_eq!(wait_port(&closed, Duration::from_secs(10)), Some(7848));
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !closed.log().contains("desktop: window opened"),
        "log:\n{}",
        closed.log()
    );
    assert!(!closed.record().unwrap().window_open);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn tray_created() {
    let case = Case::new(7851);
    let pid = case.start_recorded(&["--background"]);
    assert!(
        case.wait_log("desktop: tray created", Duration::from_secs(10)),
        "log:\n{}",
        case.log()
    );
    let mut quitter = case.spawn(&["--quit"]);
    assert!(wait_exit(&mut quitter, Duration::from_secs(20)));
    assert!(case.wait_gone(pid, Duration::from_secs(20)));
    let log = case.log();
    let quit = log.find("desktop: quit").expect("no quit line");
    let removed = log
        .find("desktop: tray removed")
        .expect("no tray removed line");
    assert!(quit < removed, "{log}");
    assert!(!log.contains("desktop: tray error"), "{log}");
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn panic_restarts_core_only() {
    let case = Case::new(7861);
    let file = case.root().join("panic");
    std::fs::write(&file, b"").unwrap();
    let case = case.with_env("HUB_TEST_PANIC_FILE", file.to_str().unwrap());
    let pid = case.start_recorded(&["--background"]);
    assert!(
        case.wait_log(
            "desktop: core restart reason=panic",
            Duration::from_secs(10)
        ),
        "log:\n{}",
        case.log()
    );
    assert!(
        wait_until(Duration::from_secs(10), || api_hub(7861)
            .is_some_and(|(c, _)| c == 200)),
        "log:\n{}",
        case.log()
    );
    assert_eq!(case.record().unwrap().pid, Some(pid));
    assert!(case.alive(pid));
    assert!(!case.log().contains("desktop: tray removed"));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn panic_forever_start_failed() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let case = Case::new(7862);
    let file = case.root().join("panic");
    std::fs::write(&file, b"").unwrap();
    let case = case.with_env("HUB_TEST_PANIC_FILE", file.to_str().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let recreate = {
        let stop = stop.clone();
        let file = file.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            while !stop.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(30) {
                let _ = std::fs::write(&file, b"");
                std::thread::sleep(Duration::from_millis(500));
            }
        })
    };
    let pid = case.start_recorded(&["--background"]);
    let failed = case.wait_log("desktop: state startFailed", Duration::from_secs(30));
    stop.store(true, Ordering::SeqCst);
    let _ = recreate.join();
    assert!(failed, "log:\n{}", case.log());
    assert!(case.alive(pid));
    assert!(!case.log().contains("desktop: tray removed"));
}

/// Starts the app with a hang file, waits for the watchdog to restart it, and removes the file.
/// Returns the new copy's pid.
fn hang_once(case: &Case, file: &Path, args: &[&str]) -> u32 {
    let old = case.start_recorded(args);
    assert!(
        case.wait_log("desktop: hang detected", Duration::from_secs(60)),
        "log:\n{}",
        case.log()
    );
    std::fs::remove_file(file).unwrap();
    let mut new = None;
    assert!(
        wait_until(Duration::from_secs(15), || {
            new = case.record().and_then(|r| r.pid).filter(|p| *p != old);
            new.is_some_and(|p| case.alive(p)) && !case.alive(old)
        }),
        "log:\n{}",
        case.log()
    );
    let new = new.unwrap();
    case.track(new);
    assert!(
        wait_until(Duration::from_secs(15), || api_hub(case.port)
            .is_some_and(|(c, _)| c == 200)),
        "log:\n{}",
        case.log()
    );
    assert!(case.log().contains("desktop: started intent=resume"));
    new
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn hang_restarts_whole_app_background() {
    let case = Case::new(7863);
    let file = case.root().join("hang");
    std::fs::write(&file, b"").unwrap();
    let case = case.with_env("HUB_TEST_HANG_FILE", file.to_str().unwrap());
    hang_once(&case, &file, &["--background"]);
    assert!(!case.record().unwrap().window_open);
    assert_eq!(case.log_count("desktop: window opened"), 0);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn hang_restarts_whole_app_full_open() {
    let case = Case::new(7864);
    let file = case.root().join("hang");
    std::fs::write(&file, b"").unwrap();
    let case = case.with_env("HUB_TEST_HANG_FILE", file.to_str().unwrap());
    hang_once(&case, &file, &[]);
    assert!(wait_until(WINDOW_LIMIT, || case
        .log()
        .split("desktop: started intent=resume")
        .nth(1)
        .is_some_and(|after| after.contains("desktop: window opened"))));
    assert!(case.record().unwrap().window_open);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn hang_limit() {
    let began = Instant::now();
    let case = Case::new(7865);
    let file = case.root().join("hang");
    std::fs::write(&file, b"").unwrap();
    let case = case.with_env("HUB_TEST_HANG_FILE", file.to_str().unwrap());
    case.start_recorded(&["--background"]);
    assert!(
        case.wait_log("desktop: hang restarts exhausted", Duration::from_secs(240)),
        "log:\n{}",
        case.log()
    );
    println!("hang restarts exhausted after {:?}", began.elapsed());
    assert_eq!(
        case.log_count("desktop: hang detected"),
        3,
        "{}",
        case.log()
    );
    let last = case.record().unwrap().pid.unwrap();
    case.track(last);
    std::thread::sleep(Duration::from_secs(30));
    assert_eq!(
        case.log_count("desktop: hang detected"),
        3,
        "{}",
        case.log()
    );
    assert_eq!(case.log_count("desktop: hang restarts exhausted"), 1);
    assert!(case.alive(last));
    std::fs::remove_file(&file).unwrap();
    assert!(
        wait_until(Duration::from_secs(15), || case
            .log()
            .split("desktop: hang restarts exhausted")
            .nth(1)
            .is_some_and(|after| after.contains("desktop: state running"))),
        "log:\n{}",
        case.log()
    );
    println!("hang_limit took {:?}", began.elapsed());
}

fn text(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_start_status_stop() {
    let case = Case::new(7871);
    let out = case.cli(&["start"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(stdout(&out).trim(), "Running: http://127.0.0.1:7871");
    let record = case.record().unwrap();
    let pid = record.pid.unwrap();
    case.track(pid);
    assert!(!record.window_open);

    let out = case.cli(&["status"]);
    assert_eq!(out.status.code(), Some(0));
    let status = stdout(&out);
    let lines: Vec<&str> = status.lines().collect();
    assert_eq!(lines[0], "Alweice Hub 0.2.0 (desktop app)");
    assert_eq!(lines[1], "App:       running");
    assert!(
        lines[2].starts_with(&format!("Core:      yes, core 0.2.0, pid {pid}, ")),
        "{status}"
    );
    let out = case.cli(&["status", "--json"]);
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["desktop"]["running"], true);
    assert_eq!(value["port"], case.record().unwrap().port.unwrap());
    assert_eq!(value["state"], "running");

    let out = case.cli(&["stop"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(stdout(&out).trim(), "Stopped.");
    assert!(case.wait_gone(pid, Duration::from_secs(20)));
    assert!(wait_until(Duration::from_secs(5), || case.refused(7871)));
    let out = case.cli(&["stop"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out).trim(), "Not running.");
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_restart_background() {
    let case = Case::new(7872);
    let old = case.start_recorded(&[]);
    assert!(wait_window_open(&case, true));
    let out = case.cli(&["restart"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let record = case.record().unwrap();
    let new = record.pid.unwrap();
    case.track(new);
    assert_ne!(new, old);
    assert!(!case.alive(old));
    assert!(!record.window_open);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_stop_forced() {
    let case = Case::new(7873).with_env("HUB_TEST_IGNORE_QUIT", "1");
    let pid = case.start_recorded(&["--background"]);
    let began = Instant::now();
    let out = case.cli(&["stop"]);
    assert!(began.elapsed() < Duration::from_secs(20));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(stdout(&out).trim(), "Stopped (forced).");
    assert!(!case.alive(pid));
    assert!(case.log().contains("desktop: quit ignored (test)"));
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_stop_does_not_kill_other_exe() {
    let case = Case::new(7874);
    let mut ping = Command::new("ping")
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    case.track(ping.id());
    let started = case.platform.processes.start_time(ping.id()).unwrap();
    files::write_desktop_file(
        &case.data_dir,
        &DesktopFile {
            app: app_exe().to_string_lossy().into_owned(),
            pid: Some(ping.id()),
            started_at: Some(hub_core::time::format_time(started)),
            port: None,
            window_open: false,
        },
    )
    .unwrap();
    let out = case.cli(&["stop"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(stdout(&out).trim(), "Not running.");
    assert!(matches!(ping.try_wait(), Ok(None)), "ping was killed");
    let _ = ping.kill();
    let _ = ping.wait();
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_port_switch() {
    let case = Case::new(7875);
    let listener = std::net::TcpListener::bind("127.0.0.1:7875").unwrap();
    let out = case.cli(&["start"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let port = case.record().unwrap().port.unwrap();
    case.track(case.record().unwrap().pid.unwrap());
    assert_ne!(port, 7875);
    assert_eq!(
        stdout(&out).trim(),
        format!("Running: http://127.0.0.1:{port}")
    );
    let status = stdout(&case.cli(&["status"]));
    assert!(
        status.contains("Core:      yes, core 0.2.0, pid "),
        "{status}"
    );
    assert!(
        status.contains(&format!("http://127.0.0.1:{port}")),
        "{status}"
    );
    let pid = case.record().unwrap().pid.unwrap();
    let out = case.cli(&["stop"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(case.wait_gone(pid, Duration::from_secs(20)));
    drop(listener);
}

#[test]
#[ignore = "run by cargo xtask desktop-lifecycle"]
fn cli_run_when_app_running() {
    let case = Case::new(7876);
    case.start_recorded(&["--background"]);
    assert_eq!(wait_port(&case, Duration::from_secs(10)), Some(7876));
    let out = case.cli(&["run", "--port", "7876"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
}
