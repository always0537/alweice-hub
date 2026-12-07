use std::io::ErrorKind;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::{Instant, UNIX_EPOCH};

use super::*;
use crate::DEFAULT_PORT;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn run_value_quotes_every_argument() {
    assert_eq!(
        format_run_value(&strings(&[r"C:\a b\x.exe", "run", "--port", "7801"])),
        r#""C:\a b\x.exe" "run" "--port" "7801""#
    );
}

#[test]
fn run_value_reads_back_unchanged() {
    let argv = strings(&[r"C:\a b\x.exe", "run", "--port", "7801"]);
    assert_eq!(parse_run_value(&format_run_value(&argv)), (argv, 7801));
}

#[test]
fn run_value_without_port_uses_default() {
    let argv = strings(&[r"C:\x\alweice-hubw.exe", "run"]);
    assert_eq!(parse_run_value(&format_run_value(&argv)).1, DEFAULT_PORT);
}

#[test]
fn run_value_of_the_node_version() {
    let value = r#""C:\Windows\System32\conhost.exe" "--headless" "C:\nvm4w\nodejs\node.exe" "C:\x\cli.js" "start" "--port" "7805""#;
    assert_eq!(
        parse_run_value(value),
        (
            strings(&[
                r"C:\Windows\System32\conhost.exe",
                "--headless",
                r"C:\nvm4w\nodejs\node.exe",
                r"C:\x\cli.js",
                "start",
                "--port",
                "7805",
            ]),
            7805
        )
    );
}

#[test]
fn run_value_with_unquoted_parts() {
    assert_eq!(
        parse_run_value(r#"C:\x.exe  /background "a b""#).0,
        strings(&[r"C:\x.exe", "/background", "a b"])
    );
}

#[test]
fn run_value_with_chinese_path() {
    let argv = strings(&[r"C:\使用者\測試 資料夾\alweice-hubw.exe", "run"]);
    assert_eq!(parse_run_value(&format_run_value(&argv)).0, argv);
}

fn unique_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!("alweice-hub-test-{}-{nanos}", std::process::id())
}

/// Deletes both test values when dropped, whether the test passed or not.
struct TestAutostart(WindowsAutostart);

impl TestAutostart {
    fn new() -> TestAutostart {
        let name = unique_name();
        TestAutostart(WindowsAutostart::with_names(
            name.clone(),
            format!("{name}-desktop"),
        ))
    }
}

impl Drop for TestAutostart {
    fn drop(&mut self) {
        let _ = self.0.unregister(AutostartItem::Npm);
        let _ = self.0.unregister(AutostartItem::Desktop);
    }
}

#[test]
fn registry_round_trip() {
    let a = TestAutostart::new();
    let a = &a.0;
    assert!(a.npm.starts_with("alweice-hub-test-"));
    assert_eq!(a.mechanism(), "logon");
    assert_eq!(
        a.query(AutostartItem::Npm).unwrap(),
        AutostartState::NotRegistered
    );

    let first = strings(&[r"C:\测试 dir\alweice-hubw.exe", "run", "--port", "7801"]);
    a.register(AutostartItem::Npm, &first).unwrap();
    assert_eq!(
        a.query(AutostartItem::Npm).unwrap(),
        AutostartState::Registered {
            argv: first,
            port: 7801
        }
    );

    let second = strings(&[r"C:\y\alweice-hubw.exe", "run"]);
    a.register(AutostartItem::Npm, &second).unwrap();
    assert_eq!(
        a.query(AutostartItem::Npm).unwrap(),
        AutostartState::Registered {
            argv: second.clone(),
            port: DEFAULT_PORT
        }
    );

    assert_eq!(
        a.query(AutostartItem::Desktop).unwrap(),
        AutostartState::NotRegistered
    );
    let desktop = strings(&[r"C:\z\Alweice Hub.exe"]);
    a.register(AutostartItem::Desktop, &desktop).unwrap();
    a.unregister(AutostartItem::Npm).unwrap();
    assert_eq!(
        a.query(AutostartItem::Npm).unwrap(),
        AutostartState::NotRegistered
    );
    assert_eq!(
        a.query(AutostartItem::Desktop).unwrap(),
        AutostartState::Registered {
            argv: desktop,
            port: DEFAULT_PORT
        }
    );
    a.unregister(AutostartItem::Npm).unwrap();
    a.unregister(AutostartItem::Desktop).unwrap();
    assert_eq!(
        a.query(AutostartItem::Desktop).unwrap(),
        AutostartState::NotRegistered
    );
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

#[test]
fn own_process_is_visible() {
    let p = WindowsProcesses;
    let me = std::process::id();
    let exe = std::env::current_exe().unwrap();
    assert!(p.is_alive(me));
    let started = p.start_time(me).unwrap();
    let now = SystemTime::now();
    assert!(started <= now + Duration::from_secs(1));
    assert!(started >= now - Duration::from_secs(600));
    assert!(same_file(&p.exe_path(me).unwrap(), &exe));
    assert!(p.exe_paths().iter().any(|e| same_file(e, &exe)));
}

fn ping() -> Child {
    Command::new("ping.exe")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn wait_until_dead(p: &WindowsProcesses, pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !p.is_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn kill_force_ends_a_process() {
    let p = WindowsProcesses;
    let mut child = ping();
    let pid = child.id();
    assert!(p.is_alive(pid));
    p.kill_force(pid).unwrap();
    let dead = wait_until_dead(&p, pid);
    let _ = child.kill();
    let _ = child.wait();
    assert!(dead);
}

/// A pid far above any Windows assigns: a recycled pid of a reaped child could belong to an
/// unrelated process by the time kill_force runs.
const ABSENT_PID: u32 = 0xFFFF_FFFC;

#[test]
fn kill_force_of_a_missing_process_is_ok() {
    let p = WindowsProcesses;
    assert!(!p.is_alive(ABSENT_PID));
    p.kill_force(ABSENT_PID).unwrap();
}

#[test]
fn kill_force_rejects_pid_zero() {
    assert!(WindowsProcesses.kill_force(0).is_err());
}

#[test]
fn kill_force_of_an_exited_unwaited_child_is_ok() {
    let mut child = Command::new("cmd.exe")
        .args(["/c", "exit"])
        .spawn()
        .unwrap();
    let pid = child.id();
    // try_wait only reads the exit code; the process handle stays open until `child` is dropped.
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    WindowsProcesses.kill_force(pid).unwrap();
}

#[test]
fn connect_loopback_reaches_a_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    WindowsNet
        .connect_loopback(port, Duration::from_secs(2))
        .unwrap();
}

#[test]
fn connect_loopback_refused_quickly() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let start = Instant::now();
    let err = WindowsNet
        .connect_loopback(port, Duration::from_secs(2))
        .unwrap_err();
    let elapsed = start.elapsed();
    println!(
        "timing: connect_refused {:.3} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    assert_eq!(err.kind(), ErrorKind::ConnectionRefused);
    assert!(elapsed < Duration::from_millis(200), "took {elapsed:?}");
}

/// Kills the spawned process when dropped.
struct Spawned(u32);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = WindowsProcesses.kill_force(self.0);
    }
}

#[test]
fn spawn_detached_starts_a_process() {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let exe = PathBuf::from(root).join("System32").join("ping.exe");
    let p = WindowsProcesses;
    let pid = p
        .spawn_detached(&exe, &strings(&["-n", "30", "127.0.0.1"]))
        .unwrap();
    let _guard = Spawned(pid);
    assert!(p.is_alive(pid));
    let name = p.exe_path(pid).unwrap();
    assert!(name.file_name().unwrap().eq_ignore_ascii_case("PING.EXE"));
}

#[test]
fn command_line_follows_windows_quoting() {
    let line = command_line(
        Path::new(r"C:\a b\x.exe"),
        &strings(&["plain", r#"say "hi""#, r"dir\", r"a\\b"]),
    );
    let text = String::from_utf16(&line[..line.len() - 1]).unwrap();
    assert_eq!(
        text,
        r#""C:\a b\x.exe" "plain" "say \"hi\"" "dir\\" "a\\b""#
    );
}

fn dir_with(file: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(file), b"").unwrap();
    dir
}

fn path_var(parts: &[String]) -> OsString {
    OsString::from(parts.join(";"))
}

#[test]
fn find_in_searches_path_entries() {
    let a = dir_with("alweice-hub.cmd");
    let b = dir_with("alweice-hub.exe");
    let a_str = a.path().to_string_lossy().into_owned();
    let b_str = b.path().to_string_lossy().into_owned();
    let a_cli = a.path().join("alweice-hub.cmd");
    let b_cli = b.path().join("alweice-hub.exe");

    let both = path_var(&[a_str.clone(), b_str.clone()]);
    assert_eq!(find_in(&both, &[]), Some(a_cli.clone()));

    let a_variant = PathBuf::from(format!("{}\\", a_str.to_uppercase()));
    assert_eq!(
        find_in(&both, std::slice::from_ref(&a_variant)),
        Some(b_cli.clone())
    );
    assert_eq!(find_in(&both, &[a_variant, b.path().to_path_buf()]), None);

    assert_eq!(find_in(OsStr::new(""), &[]), None);

    let missing = a
        .path()
        .join("does-not-exist")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        find_in(&path_var(&[missing, b_str.clone()]), &[]),
        Some(b_cli.clone())
    );

    let quoted = path_var(&[format!("\"{a_str}\""), b_str.clone()]);
    assert_eq!(find_in(&quoted, &[]), Some(a_cli));

    let empty_entries = OsString::from(format!(";;{b_str}"));
    assert_eq!(find_in(&empty_entries, &[]), Some(b_cli));
}

#[test]
fn ssh_variables_mean_no_desktop() {
    let none = |_: &str| None;
    assert!(interactive_desktop_from(none));
    assert!(!interactive_desktop_from(|n: &str| {
        (n == "SSH_CONNECTION").then(|| OsString::from("1.2.3.4 5 6.7.8.9 22"))
    }));
    assert!(!interactive_desktop_from(|n: &str| {
        (n == "SSH_TTY").then(|| OsString::from("/dev/pts/0"))
    }));
}

#[test]
fn native_platform_has_no_linger() {
    assert_eq!(NoLinger.lingering(), None);
    assert_eq!(WindowsPaths.cli_exe_name(), "alweice-hub.exe");
    assert_eq!(WindowsPaths.background_exe_name(), "alweice-hubw.exe");
}

#[test]
fn register_rejects_arguments_the_run_value_cannot_hold() {
    let a = TestAutostart::new();
    assert!(a.0.register(AutostartItem::Npm, &[]).is_err());
    for bad in [r"C:\data\", r#"say "hi""#] {
        let argv = strings(&[r"C:\x\alweice-hubw.exe", "run", bad]);
        assert!(a.0.register(AutostartItem::Npm, &argv).is_err(), "{bad}");
    }
    assert_eq!(
        a.0.query(AutostartItem::Npm).unwrap(),
        AutostartState::NotRegistered
    );
}

#[test]
fn excluded_dir_matches_either_slash() {
    let a = dir_with("alweice-hub.cmd");
    let path = OsString::from(a.path().as_os_str());
    let forward = PathBuf::from(a.path().to_string_lossy().replace('\\', "/"));
    assert_eq!(find_in(&path, &[forward]), None);
}

#[test]
fn exe_path_of_self_and_of_a_missing_pid() {
    let p = WindowsProcesses;
    let canon = |path: &Path| std::fs::canonicalize(path).unwrap();
    let mine = p.exe_path(std::process::id()).unwrap();
    assert_eq!(canon(&mine), canon(&std::env::current_exe().unwrap()));
    assert_eq!(p.exe_path(u32::MAX - 3), None);
}

#[cfg(feature = "desktop")]
#[test]
fn tray_theme_reads_without_panicking() {
    use crate::TrayTheme;
    // The value follows this machine's setting, so only the call is checked.
    let light: bool = super::WindowsTrayTheme.is_light_taskbar();
    println!("light taskbar: {light}");
}

/// A `Path` value under `HKCU\Software\alweice-hub-test-<pid>-<n>`, never `HKCU\Environment`.
/// The whole test key is deleted when dropped, whether the test passed or not.
struct TestUserPath {
    key: String,
}

impl TestUserPath {
    fn new() -> TestUserPath {
        let key = format!(r"Software\{}", unique_name());
        windows_registry::CURRENT_USER.create(&key).unwrap();
        TestUserPath { key }
    }

    fn at(&self) -> UserPathValue<'_> {
        UserPathValue {
            key: &self.key,
            name: "Path",
            broadcast: false,
        }
    }

    fn key(&self) -> windows_registry::Key {
        windows_registry::CURRENT_USER.create(&self.key).unwrap()
    }

    /// The stored text and whether it is REG_EXPAND_SZ.
    fn read(&self) -> Option<(String, bool)> {
        read_raw_string(&self.key(), "Path").unwrap()
    }
}

impl Drop for TestUserPath {
    fn drop(&mut self) {
        let _ = windows_registry::CURRENT_USER.remove_tree(&self.key);
    }
}

#[test]
fn user_path_add_keeps_variables_and_type() {
    let t = TestUserPath::new();
    assert!(t.key.starts_with(r"Software\alweice-hub-test-"));
    t.key()
        .set_expand_string("Path", r"%USERPROFILE%\bin;;C:\x")
        .unwrap();
    let dir = Path::new(r"C:\测试 dir\Alweice Hub\bin");
    add_user_path_in(&t.at(), dir).unwrap();
    let want = r"%USERPROFILE%\bin;;C:\x;C:\测试 dir\Alweice Hub\bin";
    assert_eq!(t.read(), Some((want.to_string(), true)));
    assert_eq!(
        t.key().get_type("Path").unwrap(),
        windows_registry::Type::ExpandString
    );

    // Again, with other case and a trailing backslash: no change.
    add_user_path_in(&t.at(), Path::new(r"c:\测试 DIR\alweice hub\bin\")).unwrap();
    assert_eq!(t.read(), Some((want.to_string(), true)));

    remove_user_path_in(&t.at(), dir).unwrap();
    assert_eq!(
        t.read(),
        Some((r"%USERPROFILE%\bin;;C:\x".to_string(), true))
    );
    remove_user_path_in(&t.at(), dir).unwrap();
    assert_eq!(
        t.read(),
        Some((r"%USERPROFILE%\bin;;C:\x".to_string(), true))
    );
}

#[test]
fn user_path_keeps_a_plain_string_type() {
    let t = TestUserPath::new();
    t.key().set_string("Path", r"C:\x").unwrap();
    add_user_path_in(&t.at(), Path::new(r"C:\a\bin")).unwrap();
    assert_eq!(t.read(), Some((r"C:\x;C:\a\bin".to_string(), false)));
    assert_eq!(
        t.key().get_type("Path").unwrap(),
        windows_registry::Type::String
    );
    remove_user_path_in(&t.at(), Path::new(r"C:\a\bin")).unwrap();
    assert_eq!(t.read(), Some((r"C:\x".to_string(), false)));
}

#[test]
fn user_path_missing_value() {
    let t = TestUserPath::new();
    remove_user_path_in(&t.at(), Path::new(r"C:\a\bin")).unwrap();
    assert_eq!(t.read(), None);
    add_user_path_in(&t.at(), Path::new(r"C:\a\bin")).unwrap();
    assert_eq!(t.read(), Some((r"C:\a\bin".to_string(), true)));
}

#[test]
fn user_path_long_value() {
    let t = TestUserPath::new();
    let long: Vec<String> = (0..400).map(|i| format!(r"C:\dir{i:04}\bin")).collect();
    let long = long.join(";");
    assert!(long.len() > 4096);
    t.key().set_expand_string("Path", &long).unwrap();
    add_user_path_in(&t.at(), Path::new(r"C:\a\bin")).unwrap();
    assert_eq!(t.read(), Some((format!(r"{long};C:\a\bin"), true)));
}

#[test]
fn user_path_refuses_a_separator() {
    let t = TestUserPath::new();
    t.key().set_expand_string("Path", r"C:\x").unwrap();
    assert!(add_user_path_in(&t.at(), Path::new(r"C:\a;b\bin")).is_err());
    assert!(remove_user_path_in(&t.at(), Path::new(r"C:\a;b\bin")).is_err());
    assert_eq!(t.read(), Some((r"C:\x".to_string(), true)));
}
