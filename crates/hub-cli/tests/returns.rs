#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::install_env::{Env, real_os, run_timed};
use common::{Resp, free_port, http, read_core_json, text, try_http};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 90 s");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn shown(out: &Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    )
}

struct Hub {
    e: Env,
}

struct Opened {
    working: String,
    idle: String,
}

impl Hub {
    fn new() -> Hub {
        let e = Env::new();
        let claude = e.home().join(".claude");
        fs::create_dir_all(&claude).unwrap();
        fs::write(claude.join(".credentials.json"), "").unwrap();
        fs::create_dir_all(e.tmp.join("cli")).unwrap();
        write_fake_cli(&e.tmp.join("cli"), "claude", "1.0 (Claude Code)").unwrap();
        fs::create_dir_all(e.tmp.join("work")).unwrap();
        let hub = Hub { e };
        hub.write_script(json!({}));
        hub
    }

    fn installed() -> Hub {
        let hub = Hub::new();
        let out = hub.run(
            &hub.e.downloaded("0.0.1", false),
            &["install", "--port", &free_port().to_string()],
        );
        assert!(out.status.success(), "{}", shown(&out));
        assert_eq!(hub.e.status()["runningVersion"], "0.0.1");
        hub
    }

    fn started() -> Hub {
        let hub = Hub::new();
        let exe = Path::new(env!("CARGO_BIN_EXE_alweice-hub"));
        let port = free_port().to_string();
        for args in [&["config", "set", "port", &port][..], &["start"]] {
            let out = hub.run(exe, args);
            assert!(out.status.success(), "{}", shown(&out));
        }
        hub
    }

    fn pid(&self) -> Option<u64> {
        read_core_json(&self.e.data())?["pid"].as_u64()
    }

    fn write_script(&self, history: Value) {
        let script = json!({
            "log": self.log(),
            "history": history,
            "live": {
                "start": {
                    "agentSessionId": null,
                    "models": [{"id": "default", "name": "Default"}], "model": "default",
                    "modes": [{"id": "default", "name": "Ask"}], "mode": "default",
                },
                "prompts": [
                    {"match": "#long", "steps": []},
                    {"steps": [{"type": "turn_ended", "data": {"reason": "done"}}]},
                ],
            },
        });
        fs::write(self.script(), script.to_string()).unwrap();
    }

    fn script(&self) -> PathBuf {
        self.e.tmp.join("script.json")
    }

    fn log(&self) -> PathBuf {
        self.e.tmp.join("script.log")
    }

    fn cmd(&self, exe: &Path, args: &[&str]) -> Command {
        let mut cmd = self.e.cmd(exe, args);
        cmd.env("HUB_TEST_PATH", self.e.tmp.join("cli"))
            .env("HUB_TEST_SESSION_SCRIPT", self.script())
            .env("HUB_TEST_NO_SYSTEMD", "1");
        cmd
    }

    fn run(&self, exe: &Path, args: &[&str]) -> Output {
        run_timed(self.cmd(exe, args))
    }

    fn api(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        let core = read_core_json(&self.e.data()).expect("core.json");
        let token = fs::read_to_string(self.e.data().join("token")).unwrap();
        http(
            u16::try_from(core["port"].as_u64().unwrap()).unwrap(),
            method,
            path,
            &[
                ("Authorization", &format!("Bearer {}", token.trim())),
                ("Content-Type", "application/json"),
            ],
            body.map(|body| body.to_string()).as_deref(),
        )
    }

    fn answers(&self) -> bool {
        read_core_json(&self.e.data())
            .and_then(|core| u16::try_from(core["port"].as_u64()?).ok())
            .is_some_and(|port| {
                try_http(port, "GET", "/api/auth/state", &[], None).is_ok_and(|r| r.status == 200)
            })
    }

    fn sessions(&self) -> Vec<Value> {
        let r = self.api("GET", "/api/sessions", None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["sessions"].as_array().unwrap().clone()
    }

    fn open_two(&self) -> Opened {
        let agent = json!({"kind": "claude", "dir": null, "name": "Work"});
        let r = self.api("POST", "/api/agents", Some(agent));
        assert_eq!(r.status, 201, "{}", r.body);
        let agent = r.json()["id"].clone();
        let open = |text: &str, turn_running: bool| {
            let body = json!({"agentId": agent, "cwd": self.e.tmp.join("work"), "text": text});
            let r = self.api("POST", "/api/sessions", Some(body));
            assert_eq!(r.status, 201, "{}", r.body);
            let view = r.json();
            wait_until("the first turn", || {
                let sent = self.calls().iter().any(|call| call["text"] == text);
                let sessions = self.sessions();
                let one = sessions.iter().find(|one| one["id"] == view["id"]).unwrap();
                sent && one["turnRunning"] == turn_running
            });
            view["agentSessionId"].as_str().unwrap().to_string()
        };
        let opened = Opened {
            working: open("#long work", true),
            idle: open("a question", false),
        };
        let earlier = json!({"items": [{"type": "user", "text": "earlier"}]});
        self.write_script(json!({&opened.working: earlier, &opened.idle: earlier}));
        opened
    }

    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn told_after_the_return(&self, agent_session: &str) -> Option<String> {
        let calls = self.calls();
        let back = calls
            .iter()
            .rposition(|call| call["resume"] == agent_session)?;
        calls[back..]
            .iter()
            .find(|call| call["agentSessionId"] == agent_session && call["text"].is_string())
            .and_then(|call| call["text"].as_str().map(str::to_string))
    }

    fn assert_both_are_back(&self, opened: &Opened, news: &str) {
        wait_until("both sessions", || {
            let sessions = self.sessions();
            sessions.len() == 2
                && sessions
                    .iter()
                    .all(|one| one["state"] == "running" && one["returning"] == false)
        });
        for one in [&opened.working, &opened.idle] {
            assert!(self.calls().iter().any(|call| call["resume"] == **one));
        }
        wait_until("the news", || {
            self.told_after_the_return(&opened.working).is_some()
        });
        let told = self.told_after_the_return(&opened.working).unwrap();
        assert!(told.contains(news), "{told}");
    }
}

#[test]
#[ignore]
fn a_new_version_brings_them_back() {
    if !real_os() {
        return;
    }
    let hub = Hub::installed();
    let opened = hub.open_two();
    let out = hub.run(&hub.e.downloaded("0.0.2", false), &["install"]);
    assert!(out.status.success(), "{}", shown(&out));
    assert_eq!(hub.e.status()["runningVersion"], "0.0.2");
    hub.assert_both_are_back(&opened, r#""event":"updated","version":"0.0.2""#);
}

#[test]
#[ignore]
fn after_going_back_they_are_back_too() {
    if !real_os() {
        return;
    }
    let hub = Hub::installed();
    let opened = hub.open_two();
    let new = hub.e.downloaded_with("0.0.2", &["test-bump-db"]);
    let out = hub.run(&new, &["install"]);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(text(&out.stderr).contains("Kept 0.0.1."), "{}", shown(&out));
    assert_eq!(hub.e.status()["runningVersion"], "0.0.1");
    hub.assert_both_are_back(&opened, r#""event":"not_updated""#);
}

fn end_the_agent_after_the_first_line(mut cmd: Command) -> String {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (mut child, group) = hub_platform::spawn_grouped(cmd.into()).unwrap();
        let mut line = String::new();
        let mut printed = BufReader::new(child.stdout.take().unwrap());
        printed.read_line(&mut line).await.unwrap();
        group.kill();
        child.wait().await.unwrap();
        line.trim_end().to_string()
    })
}

#[test]
fn a_restart_from_a_conversation_comes_back() {
    let hub = Hub::started();
    let opened = hub.open_two();
    let before = hub.pid().unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_alweice-hub"));
    let mut restart = hub.cmd(exe, &["restart"]);
    restart.env("ALWEICE_HUB_SESSION", hub.e.data());
    let line = end_the_agent_after_the_first_line(restart);
    assert_eq!(line, "Restarting. This conversation ends now.");
    wait_until("the restart", || {
        hub.pid().is_some_and(|pid| pid != before) && hub.answers()
    });
    hub.assert_both_are_back(&opened, r#""event":"restarted""#);
}
