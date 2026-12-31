#![allow(dead_code)]

#[cfg(feature = "test-hooks")]
pub mod install_env;
#[cfg(feature = "test-hooks")]
pub mod sessions;
#[cfg(feature = "test-hooks")]
pub mod update_env;

#[cfg(feature = "test-hooks")]
pub use hub_client::testing::scripts::sha256sums;

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub fn exe() -> Command {
    exe_at(Path::new(env!("CARGO_BIN_EXE_alweice-hub")))
}

pub fn exe_at(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    for name in [
        "HUB_DATA_DIR",
        "HUB_PORT",
        "HUB_WEB_DIR",
        "HUB_TEST_HOME",
        "HUB_TEST_PATH",
        "HUB_TEST_HANG",
        "HUB_TEST_NO_SYSTEMD",
        "HUB_TEST_REPORT_CONSOLE",
        "HUB_TEST_RUN_VALUE",
        "HUB_TEST_SERVICE_NAME",
        "HUB_TEST_HELPER",
        "HUB_TEST_RELEASE_BASE",
        "HUB_TEST_PATH_VALUE",
        "HUB_TEST_APART_ENDS",
        "ALWEICE_HUB_TERMINAL",
        "ALWEICE_HUB_SESSION",
    ] {
        cmd.env_remove(name);
    }
    cmd
}

/// Linux refuses to run a file open for writing (ETXTBSY), and a child that another thread
/// starts during the copy holds it open until it runs its program.
pub fn spawn_busy_retried(cmd: &mut Command) -> Child {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result.unwrap(),
        }
    }
}

/// On Linux written by a `cp` of its own, so no child of this process can hold it open
/// (ETXTBSY).
pub fn copy_this_build(to: &Path) {
    let from = env!("CARGO_BIN_EXE_alweice-hub");
    if cfg!(target_os = "linux") {
        let out = Command::new("cp")
            .arg("--")
            .arg(from)
            .arg(to)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "cp {from} {}: {}",
            to.display(),
            text(&out.stderr)
        );
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

pub fn hub(data: &Path, args: &[&str]) -> Command {
    let mut cmd = exe();
    cmd.env("HUB_DATA_DIR", data).args(args);
    cmd
}

pub fn password_set(data: &Path, input: &str) -> Output {
    let mut child = hub(data, &["password", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

pub struct Core {
    pub child: Child,
    pub port: u16,
    pub first_lines: Vec<String>,
    lines: Receiver<String>,
}

pub const URL_PREFIX: &str = "Alweice Hub is running at http://127.0.0.1:";

impl Core {
    pub fn start(mut cmd: Command) -> Core {
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, rx) = channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let first = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(line) => line,
            Err(_) => {
                let _ = child.kill();
                let mut err = String::new();
                let _ = child.stderr.take().unwrap().read_to_string(&mut err);
                panic!("no address line; stderr: {err}");
            }
        };
        let port = first
            .strip_prefix(URL_PREFIX)
            .and_then(|rest| rest.strip_suffix('/'))
            .unwrap_or_else(|| panic!("unexpected first line: {first}"))
            .parse()
            .unwrap();
        let mut first_lines = vec![first];
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(300)) {
            first_lines.push(line);
        }
        Core {
            child,
            port,
            first_lines,
            lines: rx,
        }
    }

    pub fn serve(data: &Path, web: &Path) -> Core {
        Core::start(hub(
            data,
            &["serve", "--port", "0", "--web-dir", web.to_str().unwrap()],
        ))
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn wait_exit(&mut self) -> Option<i32> {
        for _ in 0..200 {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("core did not exit");
    }

    pub fn rest_of_stdout(&mut self) -> String {
        let mut out = String::new();
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    pub fn stderr(&mut self) -> String {
        let mut err = String::new();
        if let Some(mut e) = self.child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        err
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Resp {
    pub status: u16,
    pub head: String,
    pub body: String,
}

impl Resp {
    pub fn headers(&self, name: &str) -> Vec<String> {
        self.head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
            .collect()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

pub fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    try_http(port, method, path, headers, body).unwrap()
}

pub fn try_http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> std::io::Result<Resp> {
    let mut r = format!("{method} {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        r.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    r.push_str("Connection: close\r\n");
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        r.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    r.push_str("\r\n");
    if let Some(b) = body {
        r.push_str(b);
    }
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    s.write_all(r.as_bytes())?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let no_head = || std::io::Error::other(format!("no whole head in the answer: {text:?}"));
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(no_head)?;
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(no_head)?;
    Ok(Resp {
        status,
        head: head.to_string(),
        body: body.to_string(),
    })
}

pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

pub fn port_lock_path(port: u16) -> PathBuf {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "unknown".to_string());
    std::env::temp_dir()
        .join(format!("alweice-hub-test-ports-{user}"))
        .join(port.to_string())
}

fn lock_port(port: u16) -> Option<File> {
    let path = port_lock_path(port);
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(e)) => panic!("cannot lock {}: {e}", path.display()),
    }
}

fn keep_port_locks(locks: impl IntoIterator<Item = File>) {
    static KEPT: Mutex<Vec<File>> = Mutex::new(Vec::new());
    KEPT.lock().unwrap().extend(locks);
}

/// The OS hands out ports from 32768 (Linux) or 49152 (Windows) up by itself: these are below.
/// Windows also reserves some ranges.
pub fn free_port() -> u16 {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};

    const FIRST: u32 = 20000;
    const COUNT: u32 = 32768 - FIRST;
    static START: OnceLock<u32> = OnceLock::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let start = *START.get_or_init(|| std::process::id() % 63 * 200);
    for _ in 0..COUNT {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = (FIRST + (start + n) % COUNT) as u16;
        let Some(lock) = lock_port(port) else {
            continue;
        };
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            keep_port_locks([lock]);
            return port;
        }
    }
    panic!("no free port in {FIRST}-32767");
}

pub fn free_ports_in_a_row(n: u16) -> (u16, Vec<std::net::TcpListener>) {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};

    const FIRST: u32 = 10000;
    const COUNT: u32 = 10000;
    static START: OnceLock<u32> = OnceLock::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let start = *START.get_or_init(|| std::process::id() % 50 * 200);
    for _ in 0..COUNT {
        let at = NEXT.fetch_add(u32::from(n), Ordering::Relaxed);
        let first = (FIRST + (start + at) % (COUNT - u32::from(n))) as u16;
        let locks: Vec<_> = (first..first + n).map_while(lock_port).collect();
        if locks.len() != usize::from(n) {
            continue;
        }
        let held: Vec<_> = (first..first + n)
            .map_while(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok())
            .collect();
        if held.len() == usize::from(n) {
            keep_port_locks(locks);
            return (first, held);
        }
    }
    panic!("no {n} free ports in a row in {FIRST}-19999");
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn read_core_json(data: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(data.join("core.json")).ok()?;
    serde_json::from_str(&text).ok()
}

pub struct DataDir {
    pub dir: tempfile::TempDir,
}

impl DataDir {
    pub fn new() -> DataDir {
        DataDir {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn run(&self, args: &[&str]) -> Output {
        hub(&self.path(), args).output().unwrap()
    }
}

impl Drop for DataDir {
    fn drop(&mut self) {
        let _ = self.run(&["stop"]);
        if let Some(core) = read_core_json(&self.path())
            && let Some(pid) = core["pid"].as_u64()
        {
            let p = hub_platform::native();
            let pid = pid as u32;
            if core["startedAt"].as_u64().is_some_and(|t| {
                p.process_started_at(pid)
                    .is_some_and(|now| now.abs_diff(t) <= 1000)
            }) {
                let _ = p.terminate(pid);
            }
        }
    }
}

pub fn installed_exe(data: &Path) -> PathBuf {
    data.join("bin")
        .join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX))
}

pub fn put_installed(data: &Path, version: Option<&str>) -> PathBuf {
    let exe = installed_exe(data);
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    copy_this_build(&exe);
    set_test_version(&exe, version);
    exe
}

pub fn sidecar(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".");
    name.push(ending);
    PathBuf::from(name)
}

pub fn set_test_version(exe: &Path, version: Option<&str>) {
    let file = sidecar(exe, "test-version");
    match version {
        Some(v) => std::fs::write(file, v).unwrap(),
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

pub fn hub_at(exe: &Path, data: &Path, args: &[&str]) -> Command {
    let mut cmd = exe_at(exe);
    cmd.env("HUB_DATA_DIR", data).args(args);
    cmd
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const APP_DIV: &str = hub_client::testing::release::APP_DIV;

pub fn web_tarball(version: &str) -> Vec<u8> {
    hub_client::testing::release::web_tarball(version)
}
