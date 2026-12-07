//! `cargo xtask release smoke <executable> --version <v>`: the release build's smoke test, on
//! the runner that built it.
//!
//! On a new temporary data folder: `--version` prints `<v>`; `serve --port 0` prints its address
//! and `GET /api/auth/state` answers 200; the core is then stopped and the folder removed. On
//! Windows the executable must also carry the `consoleAllocationPolicy` manifest entry (the
//! background core opens no console window).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const URL_PREFIX: &str = "Alweice Hub is running at ";
const CONSOLE_POLICY: &[u8] = b"consoleAllocationPolicy";

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Core(Child);

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn temp_dir() -> Result<TempDir, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "alweice-hub-release-smoke-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    Ok(TempDir(dir))
}

fn hub(exe: &Path, data: &Path) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("HUB_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env("HUB_DATA_DIR", data);
    cmd
}

/// The first line of `--version` must name `version` as a whole word.
pub fn version_matches(output: &str, version: &str) -> bool {
    output
        .lines()
        .next()
        .is_some_and(|line| line.split_whitespace().any(|w| w == version))
}

fn check_version(exe: &Path, data: &Path, version: &str) -> Result<(), String> {
    let out = hub(exe, data)
        .arg("--version")
        .output()
        .map_err(|e| format!("Cannot run {}: {e}", exe.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !version_matches(&text, version) {
        return Err(format!(
            "--version printed {:?}, expected {version}",
            text.trim()
        ));
    }
    println!("smoke: --version: {}", text.trim());
    Ok(())
}

/// `(host:port, path)` of an `http://host:port/...` address.
pub fn host_and_path(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("http://")?;
    Some(match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    })
}

fn get_status(url: &str) -> Result<u16, String> {
    let (host, path) =
        host_and_path(url).ok_or_else(|| format!("Not an http:// address: {url}"))?;
    let mut s = TcpStream::connect(host).map_err(|e| format!("Cannot connect to {host}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    answer
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| format!("No HTTP answer from {url}"))
}

fn check_serve(exe: &Path, data: &Path) -> Result<(), String> {
    let mut child = hub(exe, data)
        .args(["serve", "--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot run {} serve: {e}", exe.display()))?;
    let stdout = child.stdout.take();
    let core = Core(child);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        if let Some(stdout) = stdout {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        }
    });
    // serve's stderr is not captured: its errors are in the log above this message.
    let first = rx
        .recv_timeout(Duration::from_secs(60))
        .map_err(|e| match e {
            RecvTimeoutError::Timeout => "serve printed no address within 60 seconds".to_string(),
            RecvTimeoutError::Disconnected => {
                "serve ended without printing its address (its errors are above)".to_string()
            }
        })?;
    let base = first
        .strip_prefix(URL_PREFIX)
        .ok_or_else(|| format!("Unexpected first line from serve: {first}"))?;
    let url = format!("{}/api/auth/state", base.trim_end_matches('/'));
    let status = get_status(&url)?;
    drop(core);
    if status != 200 {
        return Err(format!("GET {url} answered {status}, expected 200"));
    }
    println!("smoke: GET {url}: 200");
    Ok(())
}

pub fn has_console_policy(bytes: &[u8]) -> bool {
    bytes
        .windows(CONSOLE_POLICY.len())
        .any(|w| w == CONSOLE_POLICY)
}

fn check_console_policy(exe: &Path) -> Result<(), String> {
    let bytes = std::fs::read(exe).map_err(|e| format!("Cannot read {}: {e}", exe.display()))?;
    if !has_console_policy(&bytes) {
        return Err(format!(
            "{} has no consoleAllocationPolicy in its manifest",
            exe.display()
        ));
    }
    println!("smoke: the manifest has consoleAllocationPolicy");
    Ok(())
}

pub fn run(exe: &Path, version: &str) -> Result<(), String> {
    crate::version::check_arg(version)?;
    let data = temp_dir()?;
    check_version(exe, &data.0, version)?;
    check_serve(exe, &data.0)?;
    if cfg!(windows) {
        check_console_policy(exe)?;
    }
    println!("smoke: passed");
    Ok(())
}
