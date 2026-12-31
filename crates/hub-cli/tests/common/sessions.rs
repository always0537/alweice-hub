#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

use super::install_env::{Env, run_timed};
use super::{Resp, free_port, read_core_json, text, try_http};

pub fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 90 s");
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn shown(out: &Output) -> String {
    format!(
        "stdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    )
}

pub struct Hub {
    pub e: Env,
}

pub struct Opened {
    pub working: String,
    pub idle: String,
}

impl Hub {
    pub fn new() -> Hub {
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

    pub fn installed() -> Hub {
        Hub::installed_with(|_, _| {})
    }

    pub fn installed_with(prepare: impl FnOnce(&Hub, &Path)) -> Hub {
        let hub = Hub::new();
        let exe = hub.e.downloaded("0.0.1", false);
        prepare(&hub, &exe);
        let out = hub.run(&exe, &["install", "--port", &free_port().to_string()]);
        assert!(out.status.success(), "{}", shown(&out));
        assert_eq!(hub.e.status()["runningVersion"], "0.0.1");
        hub
    }

    pub fn started() -> Hub {
        let hub = Hub::new();
        let exe = Path::new(env!("CARGO_BIN_EXE_alweice-hub"));
        let port = free_port().to_string();
        for args in [&["config", "set", "port", &port][..], &["start"]] {
            let out = hub.run(exe, args);
            assert!(out.status.success(), "{}", shown(&out));
        }
        hub
    }

    pub fn pid(&self) -> Option<u64> {
        read_core_json(&self.e.data())?["pid"].as_u64()
    }

    pub fn write_script(&self, history: Value) {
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
                "addPrompts": [{
                    "match": r#""event":"stop""#,
                    "steps": [{"type": "turn_ended", "data": {"reason": "done"}}],
                }],
            },
        });
        fs::write(self.script(), script.to_string()).unwrap();
    }

    pub fn script(&self) -> PathBuf {
        self.e.tmp.join("script.json")
    }

    pub fn log(&self) -> PathBuf {
        self.e.tmp.join("script.log")
    }

    pub fn cmd(&self, exe: &Path, args: &[&str]) -> Command {
        let mut cmd = self.e.cmd(exe, args);
        cmd.env("HUB_TEST_PATH", self.e.tmp.join("cli"))
            .env("HUB_TEST_SESSION_SCRIPT", self.script())
            .env("HUB_TEST_NO_SYSTEMD", "1");
        cmd
    }

    pub fn run(&self, exe: &Path, args: &[&str]) -> Output {
        run_timed(self.cmd(exe, args))
    }

    pub fn api(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        self.try_api(method, path, body).expect("no answer")
    }

    pub fn try_api(&self, method: &str, path: &str, body: Option<Value>) -> Option<Resp> {
        let core = read_core_json(&self.e.data())?;
        let token = fs::read_to_string(self.e.data().join("token")).ok()?;
        let answer = try_http(
            u16::try_from(core["port"].as_u64()?).ok()?,
            method,
            path,
            &[
                ("Authorization", &format!("Bearer {}", token.trim())),
                ("Content-Type", "application/json"),
            ],
            body.map(|body| body.to_string()).as_deref(),
        );
        answer.ok()
    }

    pub fn answers(&self) -> bool {
        read_core_json(&self.e.data())
            .and_then(|core| u16::try_from(core["port"].as_u64()?).ok())
            .is_some_and(|port| {
                try_http(port, "GET", "/api/auth/state", &[], None).is_ok_and(|r| r.status == 200)
            })
    }

    pub fn sessions(&self) -> Vec<Value> {
        let r = self.api("GET", "/api/sessions", None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["sessions"].as_array().unwrap().clone()
    }

    pub fn open_two(&self) -> Opened {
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

    pub fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    pub fn told_after_the_return(&self, agent_session: &str) -> Option<String> {
        let calls = self.calls();
        let back = calls
            .iter()
            .rposition(|call| call["resume"] == agent_session)?;
        calls[back..]
            .iter()
            .find(|call| call["agentSessionId"] == agent_session && call["text"].is_string())
            .and_then(|call| call["text"].as_str().map(str::to_string))
    }

    pub fn assert_both_are_back(&self, opened: &Opened, news: &str) {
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
