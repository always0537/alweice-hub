#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::install_env::{Env, real_os, run_timed};
use common::update_env::{self, asset};
use common::{DataDir, VERSION, free_port, hub, read_core_json, text};
use hub_client::testing::signer::TestSigner;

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
        Hub::start_with(|_, _| {})
    }

    fn start_with(more: impl FnOnce(&Path, &mut Command)) -> Hub {
        let d = DataDir::new();
        let port = free_port();
        set_port(&d, port);
        fs::create_dir_all(d.dir.path().join("temp")).unwrap();
        let mut cmd = hub(&d.path(), &["start"]);
        more(d.dir.path(), &mut cmd);
        let out = run_timed(cmd);
        assert!(out.status.success(), "{}", shown(&out));
        let pid = pid_of(&d).unwrap();
        Hub { d, port, pid }
    }

    fn temp(&self) -> PathBuf {
        self.d.dir.path().join("temp")
    }

    fn command_in_terminal_of(&self, folder: &Path, args: &[&str]) -> Command {
        let mut cmd = hub(&self.d.path(), args);
        cmd.env(TERMINAL_OF, folder);
        for name in ["TEMP", "TMP", "TMPDIR"] {
            cmd.env(name, self.temp());
        }
        cmd
    }

    fn command_in_terminal(&self, args: &[&str]) -> Command {
        self.command_in_terminal_of(&self.d.path(), args)
    }

    fn in_terminal(&self, args: &[&str]) -> Output {
        run_timed(self.command_in_terminal(args))
    }

    fn answers(&self) -> bool {
        common::try_http(self.port, "GET", "/api/auth/state", &[], None)
            .is_ok_and(|r| r.status == 200)
    }

    fn left_in_temp(&self) -> Vec<PathBuf> {
        common::files_under(&self.temp())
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

fn restarted_output(port: u16) -> String {
    format!("Stopped.\nAlweice Hub is running at http://127.0.0.1:{port}/.\n")
}

#[test]
fn a_restart_from_the_terminal_comes_back() {
    let h = Hub::start();
    let out = h.in_terminal(&["restart"]);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(
        text(&out.stdout),
        format!("{RESTARTING}\n{}", restarted_output(h.port))
    );
    assert_ne!(pid_of(&h.d), Some(h.pid));
    assert!(h.answers());
    assert_eq!(h.left_in_temp(), Vec::<PathBuf>::new());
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

#[test]
fn a_restart_that_fails_says_why_in_the_log() {
    let h = Hub::start();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    set_port(&h.d, port);
    let out = h.in_terminal(&["restart"]);
    let why =
        format!("Port {port} is in use. Use alweice-hub config set port <port> to pick another.");
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert_eq!(
        text(&out.stdout).lines().collect::<Vec<_>>(),
        [RESTARTING, "Stopped.", &why]
    );
    let log = fs::read_to_string(h.d.path().join("logs").join("core.log")).unwrap();
    let last = log.lines().last().unwrap();
    assert!(
        last.ends_with(&format!(" ERROR Restart failed: {why}")),
        "{log}"
    );
}

#[test]
fn another_hubs_terminal_changes_nothing() {
    let h = Hub::start();
    let other = h.d.dir.path().join("other");
    let out = run_timed(h.command_in_terminal_of(&other, &["restart"]));
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(text(&out.stdout), restarted_output(h.port));
}

fn write_cli_that_shows_its_environment(dir: &Path, shown: &Path) {
    let version = "2.1.337 (Claude Code)";
    if cfg!(windows) {
        let script = format!(
            "@echo off\r\nset > \"{}\"\r\necho {version}\r\n",
            shown.display()
        );
        fs::write(dir.join("claude.cmd"), script).unwrap();
        return;
    }
    let file = dir.join("claude");
    let script = format!("#!/bin/sh\nenv > '{}'\necho '{version}'\n", shown.display());
    fs::write(&file, script).unwrap();
    hub_platform::make_executable(&file).unwrap();
}

#[test]
fn the_new_hub_is_not_in_a_terminal() {
    let with_cli = |root: &Path, cmd: &mut Command| {
        cmd.env("HUB_TEST_HOME", root.join("home"))
            .env("HUB_TEST_PATH", root.join("cli"));
    };
    let h = Hub::start_with(with_cli);
    let root = h.d.dir.path();
    let environment = root.join("environment.txt");
    for dir in ["home/.claude", "cli"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    write_cli_that_shows_its_environment(&root.join("cli"), &environment);

    let mut restart = h.command_in_terminal(&["restart"]);
    with_cli(root, &mut restart);
    let out = run_timed(restart);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));

    let out = h.d.run(&["agent", "scan"]);
    assert!(out.status.success(), "{}", shown(&out));
    let seen = fs::read_to_string(&environment).unwrap_or_else(|e| panic!("{e}: {}", shown(&out)));
    assert!(seen.contains("HUB_DATA_DIR="), "{seen}");
    assert!(!seen.contains(TERMINAL_OF), "{seen}");
}

#[test]
fn a_stop_from_the_terminal_is_as_before() {
    let h = Hub::start();
    let out = h.in_terminal(&["stop"]);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(text(&out.stdout), "Stopped.\n");
    assert!(read_core_json(&h.d.path()).is_none());
}

#[test]
fn what_ends_without_a_word_is_said() {
    let h = Hub::start();
    let mut restart = h.command_in_terminal(&["restart"]);
    restart.env("HUB_TEST_APART_ENDS", "1");
    let out = run_timed(restart);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let log = h.d.path().join("logs").join("core.log");
    assert_eq!(
        text(&out.stderr).trim_end(),
        format!("This did not finish. Log: {}", log.display())
    );
    assert_eq!(h.left_in_temp(), Vec::<PathBuf>::new());
}

fn in_terminal_of(e: &Env, exe: &Path, args: &[&str]) -> Command {
    let mut cmd = e.cmd(exe, args);
    cmd.env(TERMINAL_OF, e.data());
    cmd
}

fn install_and_start(e: &Env, version: &str) {
    let port = free_port().to_string();
    e.install(&e.downloaded(version, false), &["--port", &port]);
    assert_eq!(e.status()["runningVersion"], version);
}

fn uninstalled(purge: bool, terminal_ends: bool) {
    let e = Env::new();
    install_and_start(&e, VERSION);
    let pid = pid_of(&e.d).unwrap();
    let args: &[&str] = if purge {
        &["uninstall", "--purge"]
    } else {
        &["uninstall"]
    };
    let notice = "This page closes when Alweice Hub is removed.";
    let cmd = in_terminal_of(&e, &e.exe(), args);
    if terminal_ends {
        assert_eq!(end_after_its_first_line(cmd), notice);
    } else {
        let out = run_timed(cmd);
        assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
        let said = if purge {
            "Alweice Hub and its data were removed."
        } else {
            "Alweice Hub was removed. Your data is still in "
        };
        assert!(
            text(&out.stdout).starts_with(&format!("{notice}\n{said}")),
            "{}",
            shown(&out)
        );
    }
    let removed = if purge { e.data() } else { e.bin() };
    wait_until("the uninstall", || !removed.exists());
    assert!(!hub_platform::native().is_alive(pid));
    assert_eq!(e.data().join("hub.db").exists(), !purge);
    assert!(!e.on_path());
    assert!(!e.login_start());
}

#[test]
#[ignore]
fn an_uninstall_from_the_terminal_is_done() {
    if !real_os() {
        return;
    }
    for purge in [false, true] {
        for terminal_ends in [false, true] {
            uninstalled(purge, terminal_ends);
        }
    }
}

#[test]
#[ignore]
fn an_install_from_the_terminal_is_done() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    install_and_start(&e, "0.0.1");
    let newer = e.downloaded("0.0.2", false);
    let out = run_timed(in_terminal_of(&e, &newer, &["install"]));
    fs::remove_dir_all(newer.parent().unwrap()).unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert!(
        text(&out.stdout).starts_with(
            "Installing. This terminal ends when Alweice Hub restarts.\nAlweice Hub 0.0.2 is \
             running at "
        ),
        "{}",
        shown(&out)
    );
    assert_eq!(e.status()["runningVersion"], "0.0.2");
    assert_eq!(e.installed_version(), "0.0.2");
}

fn installed_0_0_1_and_started(e: &Env) {
    common::put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
    set_port(&e.d, free_port());
    let out = e.run(&e.exe(), &["start"]);
    assert!(out.status.success(), "{}", shown(&out));
}

#[test]
fn an_update_step_is_not_sent_apart() {
    let e = Env::new();
    installed_0_0_1_and_started(&e);
    let older = e.downloaded("0.0.0", false);
    let out = run_timed(in_terminal_of(&e, &older, &["install", "--update"]));
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(
        text(&out.stderr).trim_end(),
        "Alweice Hub 0.0.1 is installed, which is newer than 0.0.0. To install an older version, \
         run alweice-hub uninstall --purge first."
    );
}

const UPDATING: &str = "Updating in the background. This terminal ends when Alweice Hub restarts.";

fn signer() -> TestSigner {
    TestSigner::from_seed([1; 32])
}

fn started_with_releases() -> Env {
    let e = Env::new();
    installed_0_0_1_and_started(&e);
    update_env::point_at(&e.exe(), &e.server, &signer());
    e
}

#[test]
fn nothing_to_update_is_said_at_once() {
    let e = started_with_releases();
    update_env::publish(&e.server, &signer(), "0.0.1", false, &[]);
    let out = run_timed(in_terminal_of(&e, &e.exe(), &["update"]));
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(text(&out.stdout), "Alweice Hub 0.0.1 is up to date.\n");
    assert!(!e.data().join("update-result.json").exists());
}

#[test]
fn an_update_finds_a_folder_named_from_here() {
    let e = started_with_releases();
    update_env::publish(&e.server, &signer(), "0.0.2", false, &[]);
    e.server.not_found("0.0.2", asset());
    let mut cmd = in_terminal_of(&e, &e.exe(), &["update"]);
    cmd.current_dir(&e.tmp).env("HUB_DATA_DIR", "data");
    let out = run_timed(cmd);
    assert!(
        text(&out.stderr).starts_with("Update failed at download: "),
        "{}",
        shown(&out)
    );
}

fn assert_fails_as_outside(e: &Env, step: &str) {
    let pid = pid_of(&e.d);
    let out = run_timed(in_terminal_of(e, &e.exe(), &["update"]));
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert_eq!(text(&out.stdout), format!("{UPDATING}\n"));
    let why = text(&out.stderr);
    assert!(
        why.starts_with(&format!("Update failed at {step}: ")),
        "{why}"
    );
    wait_until("the end of the update", || {
        hub_client::install_lock::acquire(&e.data()).is_ok()
    });
    let outside = e.run(&e.exe(), &["update"]);
    assert_eq!(text(&outside.stderr), why);
    assert_eq!(pid_of(&e.d), pid);
    assert_eq!(e.status()["runningVersion"], "0.0.1");
}

#[test]
fn an_update_that_fails_says_why() {
    let e = started_with_releases();
    update_env::publish(&e.server, &signer(), "0.0.2", false, &[]);
    e.server.not_found("0.0.2", asset());
    assert_fails_as_outside(&e, "download");

    let other = TestSigner::from_seed([2; 32]);
    update_env::publish(&e.server, &other, "0.0.2", false, &[]);
    assert_fails_as_outside(&e, "verify");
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

#[test]
#[ignore]
fn an_update_from_the_terminal_is_done() {
    if !real_os() {
        return;
    }
    for terminal_ends in [false, true] {
        let e = installed_with_releases();
        update_env::publish(&e.server, &signer(), "0.0.2", false, &[]);
        let cmd = in_terminal_of(&e, &e.exe(), &["update"]);
        if terminal_ends {
            assert_eq!(end_after_its_first_line(cmd), UPDATING);
        } else {
            let out = run_timed(cmd);
            assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
            assert_eq!(text(&out.stdout), format!("{UPDATING}\n"));
        }
        wait_until("the update", || {
            fs::read_to_string(e.data().join("update-result.json"))
                .is_ok_and(|result| result.contains(r#""status":"done""#))
        });
        assert_eq!(e.status()["runningVersion"], "0.0.2");
        assert_eq!(e.installed_version(), "0.0.2");
    }
}

#[test]
#[ignore]
fn an_update_that_goes_back_says_why() {
    if !real_os() {
        return;
    }
    let e = installed_with_releases();
    let fail_serve = update_env::sidecar_asset("test-fail-serve");
    update_env::publish(&e.server, &signer(), "0.0.2", false, &[(&fail_serve, b"")]);
    let out = run_timed(in_terminal_of(&e, &e.exe(), &["update"]));
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let why = text(&out.stderr);
    assert!(why.starts_with("Update failed at start: "), "{why}");
    assert!(why.contains("Kept 0.0.1."), "{why}");
    assert_eq!(e.status()["runningVersion"], "0.0.1");
}
