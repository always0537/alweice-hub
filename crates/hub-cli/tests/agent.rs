//! `alweice-hub agent ...` against a real core on a temporary data folder. The core gets a
//! temporary home folder and a PATH holding only a fake CLI (through `HUB_TEST_HOME` and
//! `HUB_TEST_PATH`, and through the OS variables too, so nothing real is seen even without the
//! `test-hooks` feature).

mod common;

use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{Core, http, hub, password_set};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

struct Setup {
    dir: tempfile::TempDir,
    core: Option<Core>,
}

impl Setup {
    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn port(&self) -> u16 {
        self.core.as_ref().unwrap().port
    }

    fn token(&self) -> String {
        fs::read_to_string(self.data().join("token")).unwrap()
    }

    /// `alweice-hub agent <args>` with stdin not a terminal.
    fn agent(&self, args: &[&str]) -> Output {
        self.agent_in(args, None)
    }

    fn agent_in(&self, args: &[&str], cwd: Option<&Path>) -> Output {
        let mut all = vec!["agent"];
        all.extend_from_slice(args);
        let mut cmd = hub(&self.data(), &all);
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        run(cmd)
    }

    fn api(&self, method: &str, path: &str, body: Option<&str>) -> common::Resp {
        let auth = format!("Bearer {}", self.token());
        let mut headers = vec![("Authorization", auth.as_str())];
        if method != "GET" {
            headers.push(("Content-Type", "application/json"));
        }
        http(self.port(), method, path, &headers, body)
    }
}

fn run(mut cmd: Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn assert_ok(o: &Output) {
    assert!(
        o.status.success(),
        "stdout: {}\nstderr: {}",
        stdout(o),
        stderr(o)
    );
}

/// A core with a password, `~/.claude`, `~/.claude-person` and a fake `claude` on its PATH.
fn setup() -> Setup {
    setup_with(|_, _| {})
}

/// [`setup`], with `more` called on the test folder and the core's command before it starts.
fn setup_with(more: impl FnOnce(&Path, &mut Command)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let bin = dir.path().join("bin");
    let web = dir.path().join("web");
    for d in [&home, &bin, &web] {
        fs::create_dir_all(d).unwrap();
    }
    fs::create_dir(home.join(".claude")).unwrap();
    fs::create_dir(home.join(".claude-person")).unwrap();
    write_fake_cli(&bin, "claude", "2.1.337 (Claude Code)").unwrap();
    let data = dir.path().join("data");
    assert!(
        password_set(&data, "testpass1\ntestpass1\n")
            .status
            .success()
    );
    let mut cmd = hub(&data, &["serve", "--port", "0", "--web-dir"]);
    cmd.arg(&web)
        .env("HUB_TEST_HOME", &home)
        .env("HUB_TEST_PATH", &bin)
        .env("USERPROFILE", &home)
        .env("HOME", &home)
        .env("PATH", &bin);
    more(dir.path(), &mut cmd);
    Setup {
        core: Some(Core::start(cmd)),
        dir,
    }
}

fn agents(o: &Output) -> Vec<Value> {
    let v: Value = serde_json::from_str(stdout(o).trim()).unwrap();
    v["agents"].as_array().unwrap().clone()
}

#[test]
fn without_a_core_every_agent_command_says_so() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["agent", "list"],
        vec!["agent", "list", "--json"],
        vec!["agent", "scan"],
        vec!["agent", "add", "x", "--name", "y"],
        vec!["agent", "rename", "a", "b"],
        vec!["agent", "remove", "a", "--yes"],
    ] {
        let o = run(hub(dir.path(), &args));
        assert!(!o.status.success(), "{args:?}");
        assert_eq!(
            stderr(&o).trim(),
            "core is not running; start it with alweice-hub start",
            "{args:?}"
        );
        assert_eq!(stdout(&o), "");
    }
}

#[test]
fn a_stopped_core_s_leftover_core_json_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    fs::write(
        dir.path().join("core.json"),
        format!(r#"{{"pid":1,"port":{port}}}"#),
    )
    .unwrap();
    fs::write(dir.path().join("token"), "x").unwrap();
    let o = run(hub(dir.path(), &["agent", "list"]));
    assert!(!o.status.success());
    assert_eq!(
        stderr(&o).trim(),
        "core is not running; start it with alweice-hub start"
    );
}

#[test]
fn another_core_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buf);
            let body = format!(
                r#"{{"api":{},"passwordSet":true,"signedIn":false}}"#,
                hub_client::API_VERSION + 1
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    fs::write(
        dir.path().join("core.json"),
        format!(r#"{{"pid":1,"port":{port}}}"#),
    )
    .unwrap();
    fs::write(dir.path().join("token"), "x").unwrap();
    let o = run(hub(dir.path(), &["agent", "list"]));
    assert!(!o.status.success());
    assert_eq!(
        stderr(&o).trim(),
        "This CLI and the running core are different versions; use the same version."
    );
}

#[test]
fn cli_and_api_share_one_list() {
    let s = setup();
    let o = s.agent(&["list"]);
    assert_ok(&o);
    assert_eq!(stdout(&o), "No agents yet.\n");

    let o = s.agent(&["add", "claude", "--name", "Work"]);
    assert_ok(&o);
    assert_eq!(stdout(&o), "Added \"Work\".\n");
    let o = s.agent(&["list", "--json"]);
    assert_ok(&o);
    let listed = agents(&o);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "Work");
    assert_eq!(listed[0]["isDefaultDir"], true);

    // Renamed over HTTP, seen by the CLI.
    let id = listed[0]["id"].as_str().unwrap().to_string();
    let r = s.api(
        "PATCH",
        &format!("/api/agents/{id}"),
        Some(r#"{"name":"job"}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let o = s.agent(&["list"]);
    assert_ok(&o);
    let text = stdout(&o);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["NAME", "TYPE", "FOLDER", "STATUS"]
    );
    assert!(lines[1].starts_with("job  "), "{text}");
    assert!(lines[1].contains(" (default)  Not signed in"), "{text}");
    assert_eq!(lines[2], "  → Sign in from Agent settings.");

    // Renamed by the CLI (any case), seen over HTTP.
    let o = s.agent(&["rename", "JOB", "work again"]);
    assert_ok(&o);
    assert_eq!(stdout(&o), "Renamed \"job\" to \"work again\".\n");
    let r = s.api("GET", "/api/agents", None);
    assert_eq!(r.json()["agents"][0]["name"], "work again");
}

#[test]
fn json_output_is_the_api_answer() {
    let s = setup();
    assert_ok(&s.agent(&["add", "claude", "--dir", "~/.claude-person", "--name", "p"]));
    let o = s.agent(&["list", "--json"]);
    assert_ok(&o);
    let cli: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(cli, s.api("GET", "/api/agents", None).json());

    let o = s.agent(&["scan", "--json"]);
    assert_ok(&o);
    let cli: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
    assert_eq!(cli, s.api("GET", "/api/agents/scan", None).json());
    assert_eq!(cli["clis"][0]["version"], "2.1.337");
    assert_eq!(cli["clis"].as_array().unwrap().len(), 1);
}

#[test]
fn scan_text() {
    let s = setup();
    let o = s.agent(&["scan"]);
    assert_ok(&o);
    let text = stdout(&o);
    assert!(
        text.starts_with("Detected CLIs:\n  Claude Code  "),
        "{text}"
    );
    assert!(text.contains("  2.1.337\n"), "{text}");
    assert!(
        text.ends_with("Folders:\n  ~/.claude (default)\n  ~/.claude-person\n"),
        "{text}"
    );
}

#[test]
fn errors_come_from_the_core_on_stderr() {
    let s = setup();
    assert_ok(&s.agent(&["add", "claude", "--name", "work"]));
    let o = s.agent(&[
        "add",
        "claude",
        "--dir",
        "~/.claude-person",
        "--name",
        "WORK",
    ]);
    assert!(!o.status.success());
    assert_eq!(stderr(&o).trim(), "An agent named \"WORK\" already exists.");
    assert_eq!(stdout(&o), "");
    let o = s.agent(&["add", "grok", "--name", "x"]);
    assert_eq!(stderr(&o).trim(), "Unknown agent type \"grok\".");
    let o = s.agent(&["rename", "nobody", "x"]);
    assert!(!o.status.success());
    assert_eq!(stderr(&o).trim(), "No agent named \"nobody\".");
    let o = s.agent(&["remove", "nobody"]);
    assert!(!o.status.success());
    assert_eq!(stderr(&o).trim(), "No agent named \"nobody\".");
}

#[test]
fn remove_without_a_terminal_does_not_ask() {
    let s = setup();
    assert_ok(&s.agent(&["add", "claude", "--name", "Work"]));
    let o = s.agent(&["remove", "work"]);
    assert_ok(&o);
    assert_eq!(stdout(&o), "Removed \"Work\".\n");
    assert_eq!(stderr(&o), "");
    assert_eq!(stdout(&s.agent(&["list"])), "No agents yet.\n");
    // The folder is still there.
    assert!(s.home().join(".claude").is_dir());
}

#[test]
fn a_relative_dir_is_made_absolute_by_the_cli() {
    let s = setup();
    let o = s.agent_in(
        &["add", "claude", "--dir", "./.claude-person", "--name", "p"],
        Some(&s.home()),
    );
    assert_ok(&o);
    let listed = agents(&s.agent(&["list", "--json"]));
    assert_eq!(listed[0]["isDefaultDir"], false);
    assert_eq!(
        Path::new(listed[0]["dirPath"].as_str().unwrap()),
        s.home().join(".claude-person")
    );
    // An empty --dir means the default folder.
    let o = s.agent(&["add", "claude", "--dir", "", "--name", "d"]);
    assert_ok(&o);
    let r = s.api("GET", "/api/agents", None);
    assert_eq!(r.json()["agents"][0]["isDefaultDir"], json!(true));
}

#[cfg(feature = "test-hooks")]
#[test]
fn remove_takes_the_agent_s_sessions() {
    const SESSION: &str = "8f1c2a4e-0000-4000-8000-000000000001";
    let s = setup_with(|dir, cmd| {
        let script = dir.join("script.json");
        let existing = json!({"existing": [
            {"agentSessionId": SESSION, "title": "First", "updatedAt": 1_800_000_000},
        ]});
        fs::write(&script, existing.to_string()).unwrap();
        fs::write(dir.join("home/.claude/.credentials.json"), "").unwrap();
        fs::create_dir(dir.join("work")).unwrap();
        cmd.env("HUB_TEST_SESSION_SCRIPT", &script);
    });
    let work = s.dir.path().join("work").display().to_string();
    // Once with --yes, once without a terminal: neither asks.
    for args in [&["remove", "work", "--yes"][..], &["remove", "work"][..]] {
        assert_ok(&s.agent(&["add", "claude", "--name", "Work"]));
        let id = agents(&s.agent(&["list", "--json"]))[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let body = json!({"agentId": id, "agentSessionId": SESSION, "cwd": work}).to_string();
        let r = s.api("POST", "/api/sessions/import", Some(&body));
        assert_eq!(r.status, 201, "{}", r.body);
        assert_eq!(
            s.api("GET", "/api/sessions", None).json()["sessions"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        let o = s.agent(args);
        assert_ok(&o);
        assert_eq!(stdout(&o), "Removed \"Work\".\n");
        assert_eq!(stderr(&o), "");
        assert_eq!(
            s.api("GET", "/api/sessions", None).json()["sessions"],
            json!([])
        );
    }
}
