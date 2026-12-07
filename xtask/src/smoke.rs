//! `cargo xtask smoke-scan`: what "scan" finds on this machine, through the real executable.
//!
//! Builds `dist --debug`, then on a new temporary data folder and port 7801: `password set`,
//! `serve`, waits for `GET /api/auth/state` to answer, runs `agent scan --json`, prints it, stops
//! the core and removes the folder. The core sees this machine's real home folder and PATH (no
//! `HUB_TEST_*`), so the agent CLIs found run `--version`; nothing else of theirs is run, and only
//! whether their files exist is looked at.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::dist;

const PORT: u16 = 7801;
const PASSWORD: &str = "smoke-scan-password";

fn hub(data: &Path) -> Command {
    let mut cmd = Command::new(dist::exe_path(true));
    for name in ["HUB_PORT", "HUB_WEB_DIR", "HUB_TEST_HOME", "HUB_TEST_PATH"] {
        cmd.env_remove(name);
    }
    cmd.env("HUB_DATA_DIR", data);
    cmd
}

fn set_password(data: &Path) -> Result<(), String> {
    let mut child = hub(data)
        .args(["password", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run password set: {e}"))?;
    let input = format!("{PASSWORD}\n{PASSWORD}\n");
    child
        .stdin
        .take()
        .ok_or("no stdin")?
        .write_all(input.as_bytes())
        .map_err(|e| format!("cannot write to password set: {e}"))?;
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("password set failed: {s}")),
        Err(e) => Err(format!("password set failed: {e}")),
    }
}

/// The status code of `GET /api/auth/state`, or `None` when nothing answers.
fn auth_state_status() -> Option<u16> {
    let mut s =
        TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(500))
            .ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let req = format!(
        "GET /api/auth/state HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).ok()?;
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    answer.split(' ').nth(1)?.parse().ok()
}

struct Core(Child);

impl Drop for Core {
    fn drop(&mut self) {
        // On Windows this does not remove core.json; the folder goes anyway.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn remove_folder(dir: &Path) {
    for _ in 0..5 {
        if !dir.exists() || std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    eprintln!("warning: could not remove {}", dir.display());
}

fn scan(temp: &Path) -> Result<String, String> {
    let data = temp.join("data");
    println!("==> password set");
    set_password(&data)?;
    println!("==> serve on 127.0.0.1:{PORT}");
    if auth_state_status().is_some() {
        return Err(format!("port {PORT} is already in use"));
    }
    let child = hub(&data)
        .args(["serve", "--port", &PORT.to_string(), "--web-dir"])
        .arg(temp.join("no-web"))
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start the core: {e}"))?;
    let _core = Core(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    while auth_state_status() != Some(200) {
        if Instant::now() > deadline {
            return Err("the core did not answer within 10 s".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("==> agent scan --json");
    let out = hub(&data)
        .args(["agent", "scan", "--json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run agent scan: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "agent scan failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("agent scan printed no JSON: {e}"))?;
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

pub fn run() -> bool {
    if !dist::run(true, false) {
        return false;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp: PathBuf =
        std::env::temp_dir().join(format!("alweice-smoke-{}-{stamp}", std::process::id()));
    let result = scan(&temp);
    remove_folder(&temp);
    match result {
        Ok(json) => {
            println!("{json}");
            println!("xtask smoke-scan: done");
            true
        }
        Err(e) => {
            eprintln!("xtask smoke-scan: {e}");
            false
        }
    }
}
