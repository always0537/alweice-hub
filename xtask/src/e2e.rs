//! `cargo xtask e2e`: `dist --debug`, then a core on a temporary data folder and a free port with
//! a password set, then the Playwright tests in `web/e2e/` against it. Never touches the default
//! data folder or port.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ci::{npm_program, status_ok};
use crate::dist::{self, WEB_DIR_NAME};
use crate::repo_root;

const URL_PREFIX: &str = "Alweice Hub is running at ";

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

fn hub(data: &std::path::Path) -> Command {
    let mut cmd = Command::new(dist::exe_path(true));
    for name in ["HUB_PORT", "HUB_WEB_DIR", "HUB_TEST_HOME", "HUB_TEST_PATH"] {
        cmd.env_remove(name);
    }
    cmd.env("HUB_DATA_DIR", data);
    cmd
}

fn set_password(data: &std::path::Path, password: &str) -> bool {
    let child = hub(data)
        .args(["password", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot run password set: {e}");
            return false;
        }
    };
    let input = format!("{password}\n{password}\n");
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(input.as_bytes()).is_ok());
    wrote && child.wait().is_ok_and(|s| s.success())
}

/// Starts the core on a free port and returns it with its address.
fn start_core(data: &std::path::Path) -> Option<(Core, String)> {
    let web_dir = dist::profile_dir(true).join(WEB_DIR_NAME);
    let mut child = hub(data)
        .args(["serve", "--port", "0", "--web-dir"])
        .arg(&web_dir)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| eprintln!("cannot start the core: {e}"))
        .ok()?;
    let stdout = child.stdout.take()?;
    let core = Core(child);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("core: {line}");
            let _ = tx.send(line);
        }
    });
    let first = rx
        .recv_timeout(Duration::from_secs(60))
        .map_err(|_| eprintln!("the core printed no address"))
        .ok()?;
    match first.strip_prefix(URL_PREFIX) {
        Some(url) => Some((core, url.trim_end_matches('/').to_string())),
        None => {
            eprintln!("unexpected first line from the core: {first}");
            None
        }
    }
}

pub fn run() -> bool {
    if !dist::run(true) {
        return false;
    }
    let web = repo_root().join("web");
    println!("==> npx playwright install chromium");
    if !status_ok(
        Command::new(npm_program("npx"))
            .args(["playwright", "install", "chromium"])
            .current_dir(&web),
    ) {
        return false;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp =
        TempDir(std::env::temp_dir().join(format!("alweice-e2e-{}-{stamp}", std::process::id())));
    let data = temp.0.join("data");
    let password = format!("e2e-{stamp:x}");

    println!("==> password set");
    if !set_password(&data, &password) {
        eprintln!("password set failed");
        return false;
    }
    println!("==> serve");
    let Some((core, url)) = start_core(&data) else {
        return false;
    };
    println!("==> playwright test against {url}");
    let ok = status_ok(
        Command::new(npm_program("npx"))
            .args(["playwright", "test"])
            .env("HUB_E2E_URL", &url)
            .env("HUB_E2E_PASSWORD", &password)
            .current_dir(&web),
    );
    drop(core);
    drop(temp);
    if ok {
        println!("xtask e2e: passed");
    } else {
        eprintln!("xtask e2e: failed");
    }
    ok
}
