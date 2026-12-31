mod common;

use std::fs;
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

    fn port(&self) -> u16 {
        self.core.as_ref().unwrap().port
    }

    fn token(&self) -> String {
        fs::read_to_string(self.data().join("token")).unwrap()
    }

    fn agent(&self, args: &[&str]) -> Output {
        let mut all = vec!["agent"];
        all.extend_from_slice(args);
        run(hub(&self.data(), &all))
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

fn setup() -> Setup {
    setup_with(|_, _| {})
}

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

    let o = s.agent(&["rename", "JOB", "work again"]);
    assert_ok(&o);
    assert_eq!(stdout(&o), "Renamed \"job\" to \"work again\".\n");
    let r = s.api("GET", "/api/agents", None);
    assert_eq!(r.json()["agents"][0]["name"], "work again");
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
