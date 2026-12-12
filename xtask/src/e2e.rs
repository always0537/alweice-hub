//! `cargo xtask e2e`: `dist --debug` with the test hooks, then a core on a temporary data folder
//! and a free port with a password set, a temporary home folder and a PATH holding only a fake
//! `claude`, then the Playwright tests in `web/e2e/` against it. Never touches the default data
//! folder or port, or this machine's agent CLIs.
//!
//! For the session tests the fake home also has `.claude-e2e`, an account folder that counts as
//! signed in (its `.credentials.json` holds `{}`, not a real credential), there is an empty
//! working folder `work/`, and the core reads every agent's sessions from the script file
//! `session-script.json` (`HUB_TEST_SESSION_SCRIPT`, starting as `{}`). Playwright gets the
//! script's path in `HUB_E2E_SESSION_SCRIPT` (the tests rewrite it), the working folder's in
//! `HUB_E2E_WORK_DIR` and the fake home's in `HUB_E2E_HOME` (a test takes the signed-in account's
//! `.credentials.json` away to see the agent as not signed in, then puts it back).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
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

/// The folder each run's temporary folder is made in: `<target>/e2e`.
fn e2e_root() -> PathBuf {
    dist::target_dir().join("e2e")
}

/// Git stops looking for a repo at [`e2e_root`]: the target folder is inside this repo's
/// checkout, and the tests' plain folders must not count as part of it.
const GIT_CEILING: &str = "GIT_CEILING_DIRECTORIES";

fn hub(data: &Path) -> Command {
    let mut cmd = Command::new(dist::exe_path(true));
    for name in [
        "HUB_PORT",
        "HUB_WEB_DIR",
        "HUB_TEST_HOME",
        "HUB_TEST_PATH",
        "HUB_TEST_SESSION_SCRIPT",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("HUB_DATA_DIR", data).env(GIT_CEILING, e2e_root());
    cmd
}

fn set_password(data: &Path, password: &str) -> bool {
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

/// The folders and files `fake_machine` prepares.
struct FakeMachine {
    home: PathBuf,
    bin: PathBuf,
    /// The session script the core reads (`HUB_TEST_SESSION_SCRIPT`).
    script: PathBuf,
    /// The quota script the core reads instead of the agents' real quota
    /// (`HUB_TEST_QUOTA_SCRIPT`).
    quota_script: PathBuf,
    /// An empty folder the session tests use as their working folder.
    work: PathBuf,
}

/// A home folder with an empty `.claude` and a signed-in `.claude-e2e`, a folder holding only
/// a fake `claude` that prints a version, an empty working folder, an empty session script and
/// an empty quota script: the core sees these instead of this machine's, so real CLIs, histories
/// and accounts never show up, and no quota is read over the network.
fn fake_machine(root: &Path) -> std::io::Result<FakeMachine> {
    let home = root.join("home");
    let bin = root.join("bin");
    let work = root.join("work");
    let script = root.join("session-script.json");
    let quota_script = root.join("quota-script.json");
    std::fs::create_dir_all(home.join(".claude"))?;
    std::fs::create_dir_all(home.join(".claude-e2e"))?;
    std::fs::write(home.join(".claude-e2e").join(".credentials.json"), "{}")?;
    std::fs::create_dir_all(&work)?;
    std::fs::write(&script, "{}")?;
    std::fs::write(&quota_script, "{}")?;
    std::fs::create_dir_all(&bin)?;
    if cfg!(windows) {
        std::fs::write(
            bin.join("claude.cmd"),
            "@echo off\r\necho 9.9.9 (Claude Code)\r\n",
        )?;
    } else {
        let path = bin.join("claude");
        std::fs::write(&path, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n")?;
        make_executable(&path)?;
    }
    Ok(FakeMachine {
        home,
        bin,
        script,
        quota_script,
        work,
    })
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Starts the core on a free port, with the fake machine's home folder, PATH, session script and
/// quota script (through the test hooks), and returns it with its address.
fn start_core(data: &Path, machine: &FakeMachine) -> Option<(Core, String)> {
    let web_dir = dist::profile_dir(true).join(WEB_DIR_NAME);
    let mut child = hub(data)
        .args(["serve", "--port", "0", "--web-dir"])
        .arg(&web_dir)
        .env("HUB_TEST_HOME", &machine.home)
        .env("HUB_TEST_PATH", &machine.bin)
        .env("HUB_TEST_SESSION_SCRIPT", &machine.script)
        .env("HUB_TEST_QUOTA_SCRIPT", &machine.quota_script)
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
    if !dist::run(true, true) {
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
    // Under the build's target folder rather than the system temp folder: on GitHub's Windows
    // runners the system temp folder is on C:, which Defender's signature update keeps busy for
    // the first minutes of a job, and every database write of the core then waits on it; the
    // target folder is on D: with the build. The process id and the time keep two runs at once
    // apart.
    let root = e2e_root();
    let temp = TempDir(root.join(format!("alweice-e2e-{}-{stamp}", std::process::id())));
    let data = temp.0.join("data");
    let password = format!("e2e-{stamp:x}");

    println!("==> password set");
    if !set_password(&data, &password) {
        eprintln!("password set failed");
        return false;
    }
    let machine = match fake_machine(&temp.0) {
        Ok(machine) => machine,
        Err(e) => {
            eprintln!("cannot prepare the fake home and PATH: {e}");
            return false;
        }
    };
    println!("==> serve");
    let Some((core, url)) = start_core(&data, &machine) else {
        return false;
    };
    println!("==> playwright test against {url}");
    let ok = status_ok(
        Command::new(npm_program("npx"))
            .args(["playwright", "test"])
            .env("HUB_E2E_URL", &url)
            .env("HUB_E2E_PASSWORD", &password)
            .env("HUB_E2E_SESSION_SCRIPT", &machine.script)
            .env("HUB_E2E_QUOTA_SCRIPT", &machine.quota_script)
            .env("HUB_E2E_WORK_DIR", &machine.work)
            .env("HUB_E2E_HOME", &machine.home)
            .env(GIT_CEILING, &root)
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
