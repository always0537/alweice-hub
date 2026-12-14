//! Runs the built `alweice-hub` against temporary data folders. Never with the default folder or
//! port: every child gets `HUB_DATA_DIR` (or, with `HUB_TEST_HOME`, a temporary home).

#![allow(dead_code)]

#[cfg(feature = "test-hooks")]
pub mod install_env;
#[cfg(feature = "test-hooks")]
pub mod update_env;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub fn exe() -> Command {
    exe_at(Path::new(env!("CARGO_BIN_EXE_alweice-hub")))
}

/// `exe` without any `HUB_*` variable of the test's own environment.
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
    ] {
        cmd.env_remove(name);
    }
    cmd
}

/// `cmd.spawn()`, tried again for up to a second while the OS says the executable is busy.
///
/// Linux refuses to run a file some process has open for writing (ETXTBSY, "Text file busy").
/// The tests of one file run in parallel threads of one process, and many copy this build's
/// executable before running it. `fs::copy` closes the copy before it returns, but when another
/// thread starts a child while the copy is open, that child gets its own handle to the open
/// file and keeps it until it replaces itself with the program it runs (the handle is
/// close-on-exec). Running the copy in that moment fails, however the copy was written and
/// closed. The handle is gone within milliseconds, so waiting a little is enough.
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

/// Copies this build's executable to `to` (made or replaced), so that running the copy is never
/// refused as busy.
///
/// On Linux the copy is written by a `cp` of its own: a copy this process wrote itself could be
/// held open for writing by a child another thread starts meanwhile (see
/// [`spawn_busy_retried`]), and running it then fails with ETXTBSY. Written by a separate
/// process, which starts nothing else, the file is never open here, whoever runs it and however
/// (`output`, `spawn`, `Core::start`). Elsewhere a plain `fs::copy`.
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

/// `alweice-hub <args>` with `HUB_DATA_DIR=<data>`.
pub fn hub(data: &Path, args: &[&str]) -> Command {
    let mut cmd = exe();
    cmd.env("HUB_DATA_DIR", data).args(args);
    cmd
}

/// `password set` with `input` on stdin (not a terminal).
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
    /// Starts `cmd` (a `serve`) and waits for the address line.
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

    /// `serve --port 0 --web-dir <web>` on `data`.
    pub fn serve(data: &Path, web: &Path) -> Core {
        Core::start(hub(
            data,
            &["serve", "--port", "0", "--web-dir", web.to_str().unwrap()],
        ))
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to 20 s for the process to end.
    pub fn wait_exit(&mut self) -> Option<i32> {
        for _ in 0..200 {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("core did not exit");
    }

    /// What the core printed after the first lines, once it has exited.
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
    /// Every value of header `name` (lower-case).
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

/// A raw HTTP/1.1 request with `Host: 127.0.0.1:<port>` (unless `headers` already has a Host)
/// and `Connection: close`.
pub fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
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
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(r.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Resp {
        status,
        head: head.to_string(),
        body: body.to_string(),
    }
}

/// Every file under `dir`, recursively.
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

/// A port nothing listens on right now, from 20000–32767 (above 7800, below the ports the OS
/// hands out by itself); never the same one twice in this process.
///
/// The OS picks the port of a `bind` to port 0, and of every outgoing connection, from its own
/// range (Linux's `ip_local_port_range`, 32768–60999 by default; Windows' dynamic ports,
/// 49152–65535) and hands a port out again as soon as nothing holds it. A port the OS chose for
/// this function and that was let go could so go to another test's fake Release server (or
/// anything else binding port 0) before the install it was meant for binds it: "Port <n> is in
/// use". Below both ranges no port is handed out by the OS. A counter keeps the tests of this
/// process apart; its start depends on the process id, so that test processes running at the
/// same time rarely meet. Each port is first bound on 127.0.0.1 and let go; one that cannot be
/// bound (in use, or reserved, as Windows does with some ranges) is skipped.
pub fn free_port() -> u16 {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};

    const FIRST: u32 = 20000;
    const COUNT: u32 = 32768 - FIRST;
    // 63 starts 200 ports apart; one test process uses far fewer.
    static START: OnceLock<u32> = OnceLock::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let start = *START.get_or_init(|| std::process::id() % 63 * 200);
    for _ in 0..COUNT {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = (FIRST + (start + n) % COUNT) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port in {FIRST}-32767");
}

/// `n` ports in a row that are free, each held by the listener returned with it until the
/// caller lets it go: for `install --port auto`, which tries ports one after another. Taken from
/// 10000-19999, below `free_port`'s range (whose next ports go to other tests) and below the
/// OS's; a counter and the process id keep tests and test processes apart, as in `free_port`.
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
        let held: Vec<_> = (first..first + n)
            .map_while(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok())
            .collect();
        if held.len() == usize::from(n) {
            return (first, held);
        }
    }
    panic!("no {n} free ports in a row in {FIRST}-19999");
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `core.json` in `data`, parsed; `None` when missing.
pub fn read_core_json(data: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(data.join("core.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// A data folder whose background core (if any) is stopped when the test ends, also when it
/// fails: `stop`, then, if `core.json` still names a live process, that process is ended.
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

    /// `alweice-hub <args>` on this folder.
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
            // Only a core this test started: same creation time as recorded.
            if core["startedAt"].as_u64().is_some_and(|t| {
                p.process_started_at(pid)
                    .is_some_and(|now| now.abs_diff(t) <= 1000)
            }) {
                let _ = p.terminate(pid);
            }
        }
    }
}

/// `<data>/bin/alweice-hub(.exe)`.
pub fn installed_exe(data: &Path) -> PathBuf {
    data.join("bin")
        .join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX))
}

/// Puts this build's executable where an install would (`<data>/bin/`), with `version` in its
/// `.test-version` file when given; the path.
pub fn put_installed(data: &Path, version: Option<&str>) -> PathBuf {
    let exe = installed_exe(data);
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    copy_this_build(&exe);
    set_test_version(&exe, version);
    exe
}

/// `<exe>.<ending>`, the test build's sidecar files.
pub fn sidecar(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".");
    name.push(ending);
    PathBuf::from(name)
}

/// Writes (or, with `None`, removes) `<exe>.test-version`.
pub fn set_test_version(exe: &Path, version: Option<&str>) {
    let file = sidecar(exe, "test-version");
    match version {
        Some(v) => std::fs::write(file, v).unwrap(),
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// `alweice-hub <args>` run as `exe`, on `data`.
pub fn hub_at(exe: &Path, data: &Path, args: &[&str]) -> Command {
    let mut cmd = exe_at(exe);
    cmd.env("HUB_DATA_DIR", data).args(args);
    cmd
}

/// What the package version is unless a `.test-version` says otherwise.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The body of the fake web app's `index.html`: "the sign-in page" for these tests.
pub const APP_DIV: &str = r#"<div id="app"></div>"#;

/// A fake `alweice-web.tar.gz`: `index.html`, `assets/x.js` and `version.txt`.
pub fn web_tarball(version: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let files: [(&str, String); 3] = [
        (
            "index.html",
            format!("<!doctype html><title>Alweice Hub</title>{APP_DIV}"),
        ),
        ("assets/x.js", "console.log(1)".to_string()),
        ("version.txt", format!("{version}\n")),
    ];
    for (name, body) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, body.as_bytes())
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// SHA-256 as 64 lowercase hex characters.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A `SHA256SUMS` for the files.
pub fn sha256sums(files: &[(&str, &[u8])]) -> String {
    files
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha256_hex(bytes)))
        .collect()
}
