#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::install_env::{Env, real_os, run_timed};
use common::update_env;
use common::{DataDir, free_port, hub, read_core_json, text};
use hub_client::testing::signer::TestSigner;
use serde_json::{Value, json};

const TERMINAL_OF: &str = "ALWEICE_HUB_TERMINAL";
const RESTARTING: &str = "Restarting. This terminal ends now.";

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 90 s");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn end_after_its_first_line(mut cmd: Command) -> String {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    line.trim_end().to_string()
}

fn shown(out: &Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    )
}

struct Hub {
    d: DataDir,
    port: u16,
    pid: u32,
}

impl Hub {
    fn start() -> Hub {
        let d = DataDir::new();
        let port = free_port();
        set_port(&d, port);
        fs::create_dir_all(d.dir.path().join("temp")).unwrap();
        let out = run_timed(hub(&d.path(), &["start"]));
        assert!(out.status.success(), "{}", shown(&out));
        let pid = pid_of(&d).unwrap();
        Hub { d, port, pid }
    }

    fn temp(&self) -> PathBuf {
        self.d.dir.path().join("temp")
    }

    fn command_in_terminal(&self, args: &[&str]) -> Command {
        let mut cmd = hub(&self.d.path(), args);
        cmd.env(TERMINAL_OF, self.d.path());
        for name in ["TEMP", "TMP", "TMPDIR"] {
            cmd.env(name, self.temp());
        }
        cmd
    }

    fn answers(&self) -> bool {
        common::try_http(self.port, "GET", "/api/auth/state", &[], None)
            .is_ok_and(|r| r.status == 200)
    }
}

fn set_port(d: &DataDir, port: u16) {
    let out = d.run(&["config", "set", "port", &port.to_string()]);
    assert!(out.status.success(), "{}", shown(&out));
}

fn pid_of(d: &DataDir) -> Option<u32> {
    read_core_json(&d.path())?["pid"]
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())
}

#[test]
fn a_restart_goes_on_without_its_terminal() {
    let h = Hub::start();
    let line = end_after_its_first_line(h.command_in_terminal(&["restart"]));
    assert_eq!(line, RESTARTING);
    wait_until("the restart", || {
        pid_of(&h.d).is_some_and(|pid| pid != h.pid) && h.answers()
    });
}

fn in_terminal_of(e: &Env, exe: &Path, args: &[&str]) -> Command {
    let mut cmd = e.cmd(exe, args);
    cmd.env(TERMINAL_OF, e.data());
    cmd
}

const UPDATING: &str = "Updating in the background. This terminal ends when Alweice Hub restarts.";

fn signer() -> TestSigner {
    TestSigner::from_seed([1; 32])
}

fn installed_with_releases() -> Env {
    let e = Env::new();
    let first = e.downloaded("0.0.1", false);
    update_env::point_at(&first, &e.server, &signer());
    let port = free_port().to_string();
    e.install(&first, &["--port", &port]);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
    e
}

fn update_result(e: &Env) -> Result<Value, String> {
    let text = fs::read_to_string(e.data().join("update-result.json"));
    let text = text.map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("{e}: {text}"))
}

fn running_version(e: &Env) -> Value {
    let not_being_replaced = Path::new(env!("CARGO_BIN_EXE_alweice-hub"));
    let out = e.run(not_being_replaced, &["status", "--json"]);
    assert!(out.status.success(), "{}", shown(&out));
    let status: Value = serde_json::from_str(&text(&out.stdout)).unwrap();
    status["runningVersion"].clone()
}

fn last_lines(path: &Path, count: usize) -> String {
    let text = match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => return e.to_string(),
    };
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

struct ToldOnFailure<'a> {
    e: &'a Env,
    terminal_ends: bool,
}

impl ToldOnFailure<'_> {
    fn found(&self) -> String {
        let result = update_result(self.e);
        let pid = result.as_ref().ok().and_then(|r| r["pid"].as_u64());
        let process = match pid.and_then(|pid| u32::try_from(pid).ok()) {
            Some(pid) if hub_platform::native().is_alive(pid) => format!("{pid} is alive"),
            Some(pid) => format!("{pid} is gone"),
            None => "no pid in the result".to_string(),
        };
        format!(
            "terminal closed first: {}\nupdate-result.json: {}\nprocess: {process}\ncore.log ends with:\n{}",
            self.terminal_ends,
            result.map_or_else(|why| why, |result| result.to_string()),
            last_lines(&self.e.data().join("logs").join("core.log"), 40),
        )
    }
}

impl Drop for ToldOnFailure<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.found());
        }
    }
}

#[test]
#[ignore]
fn an_update_from_the_terminal_is_done() {
    if !real_os() {
        return;
    }
    for terminal_ends in [false, true] {
        let e = installed_with_releases();
        let _told = ToldOnFailure {
            e: &e,
            terminal_ends,
        };
        update_env::publish(&e.server, &signer(), "0.0.2", false, &[]);
        let cmd = in_terminal_of(&e, &e.exe(), &["update"]);
        if terminal_ends {
            assert_eq!(end_after_its_first_line(cmd), UPDATING);
        } else {
            let out = run_timed(cmd);
            assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
            assert_eq!(text(&out.stdout), format!("{UPDATING}\n"));
        }
        wait_until("the new Hub", || {
            let status = update_result(&e).map(|result| result["status"].clone());
            assert_ne!(status, Ok(json!("failed")), "the update failed");
            running_version(&e) == "0.0.2"
        });
        wait_until("the end of the update", || {
            hub_client::install_lock::acquire(&e.data()).is_ok()
        });
        assert_eq!(e.status()["runningVersion"], "0.0.2");
        assert_eq!(e.installed_version(), "0.0.2");
    }
}
