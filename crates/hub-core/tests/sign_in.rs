//! `/api/agents/sign-ins` and `/api/agents/{id}/sign-in*` (PRD-45), with fake CLIs in the
//! core's own `bin`: no real CLI and no real account is ever touched. Another machine is another
//! core in this process, or a fake (`common::remote`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::live::{self, PASSWORD, wait_until};
use common::machines::{browser, connect_route, connect_to, route_to, with_token};
use common::remote::ok_remote;
use common::{JSON, Resp, Socket, TestCore, files_under, next, sign_in, try_connect};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};

const LIST: &str = "/api/agents/sign-ins";
const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

const CLAUDE_URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=x&state=Zq81vLw3";
const AGY_URL: &str = "https://accounts.google.com/o/oauth2/auth?client_id=x&state=Yt52mKe9";
const CODEX_URL: &str = "https://auth.openai.com/codex/device?x=Wb37nRc4";
const CODEX_CODE: &str = "QRST-UVWXY";

/// What a CLI could print of the account, on stderr before the prompt and on stdout after the
/// code.
const SECRET_ERR: &str = "sk-ant-oat01-stderr-5fJ2kQ9xV7bN3mT8";
const SECRET_OUT: &str = "sk-ant-ort01-stdout-8hL4wR6zC1pD5gS2";

const INCOMPLETE: &str = "That doesn't look like the full code.";

fn claude() -> CliScript {
    CliScript {
        stdout: vec![
            "If the browser didn't open, visit:".into(),
            CLAUDE_URL.into(),
        ],
        prompt: "Paste code here if prompted > ".into(),
        stderr: vec![format!("debug: token {SECRET_ERR}")],
        replies: vec![(
            "good".into(),
            vec![format!("Login successful. {SECRET_OUT}")],
        )],
        err_replies: vec![
            ("half".into(), vec![INCOMPLETE.into()]),
            ("bad".into(), vec!["That code wasn't accepted.".into()]),
        ],
        exits: vec![("good".into(), 0), ("bad".into(), 1)],
        exit_code: 9,
        ..CliScript::default()
    }
}

fn agy() -> CliScript {
    CliScript {
        stdout: vec![format!("  {AGY_URL}"), "Paste the code:".into()],
        replies: vec![("good".into(), vec!["Signed in.".into()])],
        err_replies: vec![("bad".into(), vec!["Error: token exchange failed".into()])],
        exits: vec![("good".into(), 0), ("bad".into(), 1)],
        exit_code: 9,
        ..CliScript::default()
    }
}

/// A Codex that says the sign-in worked once the file `done` exists.
fn codex(done: &Path) -> CliScript {
    let reply = |result: &str| format!(r#"{{"id":{{{{id}}}},"result":{}}}"#, result.trim());
    let init = include_str!("../../hub-agent-codex/tests/fixtures/codex/initialize.json");
    let login = json!({"type": "chatgptDeviceCode", "loginId": "id-1",
                       "verificationUrl": CODEX_URL, "userCode": CODEX_CODE});
    let completed = json!({"method": "account/login/completed",
                           "params": {"loginId": "id-1", "success": true, "error": null}});
    CliScript {
        replies: vec![
            ("\"initialize\"".into(), vec![reply(init)]),
            (
                "\"account/login/start\"".into(),
                vec![reply(&login.to_string()), completed.to_string()],
            ),
        ],
        waits: vec![("account/login/completed".into(), done.to_path_buf())],
        ..CliScript::default()
    }
}

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    core_with(|_| {})
}

fn core_with(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    let mut c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    configure(&mut c);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

/// An agent of `kind` in its default folder, with a fake CLI doing `script`: its id, and the
/// CLI (for [`read_recording`]).
fn agent(c: &TestCore, kind: &str, script: &CliScript) -> (String, PathBuf) {
    let cli = write_recording_cli(&c.bin(), kind, script).unwrap();
    (add(c, kind, None), cli)
}

fn add(c: &TestCore, kind: &str, dir: Option<&Path>) -> String {
    let body = json!({ "kind": kind, "dir": dir, "name": format!("my {kind}") }).to_string();
    let r = with_token(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn sign_in_path(agent: &str) -> String {
    format!("/api/agents/{agent}/sign-in")
}

/// Starts a sign-in of `agent` (or finds the one that goes on).
fn start(c: &TestCore, cookie: &str, agent: &str) -> Value {
    let r = browser(c, cookie, "POST", &sign_in_path(agent), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn send_code(c: &TestCore, cookie: &str, agent: &str, attempt: &str, code: &str) -> Resp {
    let body = json!({ "attempt": attempt, "code": code }).to_string();
    let path = format!("{}/code", sign_in_path(agent));
    browser(c, cookie, "POST", &path, Some(&body))
}

fn cancel(c: &TestCore, cookie: &str, agent: &str, attempt: &str) -> Resp {
    let path = format!("{}?attempt={attempt}", sign_in_path(agent));
    browser(c, cookie, "DELETE", &path, None)
}

/// The agent's sign-in in `GET /api/agents/sign-ins`; `null` without one.
fn shown(c: &TestCore, cookie: &str, agent: &str) -> Value {
    let r = browser(c, cookie, "GET", LIST, None);
    assert_eq!(r.status, 200, "{}", r.body);
    let list = r.json()["signIns"].as_array().unwrap().clone();
    list.into_iter()
        .find(|s| s["agentId"] == agent)
        .unwrap_or(Value::Null)
}

/// Asks until the agent's sign-in is in `state`; what it shows then.
fn until(c: &TestCore, cookie: &str, agent: &str, state: &str) -> Value {
    let mut last = Value::Null;
    wait_until(state, || {
        last = shown(c, cookie, agent);
        last["state"] == state
    });
    last
}

/// Starts a sign-in and waits until it asks for a code; its `attempt`.
fn waiting(c: &TestCore, cookie: &str, agent: &str) -> String {
    let attempt = start(c, cookie, agent)["attempt"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        until(c, cookie, agent, "paste_code")["attempt"],
        attempt.as_str()
    );
    attempt
}

fn ended(agent: &str, attempt: &str, state: &str, reason: Value) -> Value {
    json!({"agentId": agent, "attempt": attempt, "state": state, "url": null, "code": null,
           "incomplete": false, "reason": reason})
}

fn assert_gone(pids: &[u32]) {
    let platform = hub_platform::native();
    wait_until("the CLI to end", || {
        !pids.iter().any(|pid| platform.is_alive(*pid))
    });
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// The core's events from the start of its run, and its machines'; the `hello` read.
fn events(c: &TestCore) -> (Socket, Value) {
    let mut socket = try_connect(c, "since=0&m=", &[("Authorization", &c.bearer())]).unwrap();
    let hello = next(&mut socket);
    assert_eq!(hello["type"], "hello");
    (socket, hello)
}

/// The next `agent.account`, and every event before it.
fn until_told(socket: &mut Socket) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        events.push(next(socket));
        if events.last().unwrap()["type"] == "agent.account" {
            return events;
        }
    }
}

/// Every event of the core itself sent so far and not read yet.
fn sent(c: &TestCore, socket: &mut Socket) -> Vec<Value> {
    c.sessions().publish("test.marker", None, json!({}));
    let mut events = Vec::new();
    loop {
        let event = next(socket);
        if event["type"] == "test.marker" {
            return events;
        }
        events.push(event);
    }
}

/// None of `needles` in any file under the data folder, nor in `events`.
fn assert_nowhere(c: &TestCore, events: &[Value], needles: &[&str]) {
    let files = files_under(&c.data_dir());
    assert!(files.iter().any(|f| f.ends_with("hub.db")));
    let events = serde_json::to_string(events).unwrap();
    for needle in needles {
        for file in &files {
            let bytes = fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{needle} in {}",
                file.display()
            );
        }
        assert!(!events.contains(needle), "{needle} in an event");
    }
}

#[test]
fn a_sign_in_from_start_to_end() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    let first = start(&c, &cookie, &id);
    let attempt = first["attempt"].as_str().unwrap();
    assert_eq!(first, ended(&id, attempt, "starting", Value::Null));

    assert_eq!(
        until(&c, &cookie, &id, "paste_code"),
        json!({"agentId": id, "attempt": attempt, "state": "paste_code", "url": CLAUDE_URL,
               "code": null, "incomplete": false, "reason": null})
    );
    let r = send_code(&c, &cookie, &id, attempt, "  good#code \n");
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(
        until(&c, &cookie, &id, "succeeded"),
        ended(&id, attempt, "succeeded", Value::Null)
    );
    assert_eq!(read_recording(&cli).unwrap().stdin, ["good#code"]);

    let (_, hello) = events(&c);
    let list = browser(&c, &cookie, "GET", LIST, None).json();
    assert_eq!(list["run"], hello["data"]["run"]);
    assert!(list["run"].is_string());
}

#[test]
fn a_device_code_is_shown() {
    let (c, cookie) = core();
    let done = c.dir.path().join("done");
    let (id, _) = agent(&c, "codex", &codex(&done));
    let attempt = start(&c, &cookie, &id)["attempt"].clone();
    let attempt = attempt.as_str().unwrap();
    assert_eq!(
        until(&c, &cookie, &id, "enter_code"),
        json!({"agentId": id, "attempt": attempt, "state": "enter_code", "url": CODEX_URL,
               "code": CODEX_CODE, "incomplete": false, "reason": null})
    );
    let r = send_code(&c, &cookie, &id, attempt, "x");
    assert_error(&r, 409, "SIGN_IN_CHANGED");
    fs::write(&done, "").unwrap();
    assert_eq!(
        until(&c, &cookie, &id, "succeeded"),
        ended(&id, attempt, "succeeded", Value::Null)
    );
}

#[test]
fn an_incomplete_code_goes_back() {
    let (c, cookie) = core();
    let said = c.dir.path().join("said");
    let script = CliScript {
        waits: vec![(INCOMPLETE.into(), said.clone())],
        ..claude()
    };
    let (id, _) = agent(&c, "claude", &script);
    let attempt = waiting(&c, &cookie, &id);
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "half").status, 204);
    assert_eq!(
        shown(&c, &cookie, &id),
        ended(&id, &attempt, "checking", Value::Null)
    );
    fs::write(&said, "").unwrap();
    let back = until(&c, &cookie, &id, "paste_code");
    assert_eq!(back["incomplete"], true);
    assert_eq!(back["url"], CLAUDE_URL);
    assert_eq!(back["attempt"], attempt.as_str());
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "good").status, 204);
    until(&c, &cookie, &id, "succeeded");
}

#[test]
fn a_refused_code_fails() {
    let (c, cookie) = core();
    let (id, _) = agent(&c, "agy", &agy());
    let attempt = waiting(&c, &cookie, &id);
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "4/bad").status, 204);
    assert_eq!(
        until(&c, &cookie, &id, "failed"),
        ended(&id, &attempt, "failed", json!("code_not_accepted"))
    );
}

#[test]
fn a_second_start_is_the_same_sign_in() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let pid = read_recording(&cli).unwrap().pid;

    let other_browser = sign_in(&c);
    let again = start(&c, &other_browser, &id);
    assert_eq!(again["attempt"], attempt.as_str());
    assert_eq!(again["state"], "paste_code");
    assert_eq!(again["url"], CLAUDE_URL);
    assert_eq!(read_recording(&cli).unwrap().pid, pid);

    // Another agent signs in at the same time.
    let (other, _) = agent(&c, "agy", &agy());
    waiting(&c, &cookie, &other);
    assert_eq!(shown(&c, &cookie, &id)["state"], "paste_code");
    assert!(hub_platform::native().is_alive(pid));
}

#[test]
fn what_cannot_sign_in() {
    let (c, cookie) = core();
    let r = browser(
        &c,
        &cookie,
        "POST",
        &sign_in_path("01NOSUCHAGENT"),
        Some("{}"),
    );
    assert_error(&r, 404, "NOT_FOUND");

    let folder = c.home().join(".claude-work");
    fs::create_dir(&folder).unwrap();
    let cli = write_recording_cli(&c.bin(), "claude", &claude()).unwrap();
    let id = add(&c, "claude", Some(&folder));
    let refused = |status: &str| {
        let agents = with_token(&c, "GET", "/api/agents", None).json();
        let agent = &agents["agents"][0];
        assert_eq!(agent["status"], status);
        let r = browser(&c, &cookie, "POST", &sign_in_path(&id), Some("{}"));
        assert_error(&r, 409, "CANNOT_SIGN_IN");
        assert!(agent["hint"].is_string());
        assert_eq!(r.json()["error"]["message"], agent["hint"]);
        assert_eq!(shown(&c, &cookie, &id), Value::Null);
    };
    fs::remove_dir(&folder).unwrap();
    refused("dir_missing");
    assert!(!folder.exists());
    fs::remove_file(&cli).unwrap();
    refused("cli_not_found");
}

#[test]
fn codes_that_are_not_taken() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let too_long = "x".repeat(4097);
    for code in ["", " \n ", "a\nb", "a\tb", &too_long] {
        let r = send_code(&c, &cookie, &id, &attempt, code);
        assert_error(&r, 400, "BAD_REQUEST");
        assert_eq!(
            r.json()["error"]["message"],
            "\"code\" must be one line of 1 to 4096 characters."
        );
    }
    let path = format!("{}/code", sign_in_path(&id));
    let no_text = json!({ "attempt": attempt, "code": 5 }).to_string();
    for body in ["[]", "{}", r#"{"attempt": 1, "code": "x"}"#, &no_text] {
        let r = browser(&c, &cookie, "POST", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    // Looked at before the attempt is.
    let r = send_code(&c, &cookie, &id, "another", "");
    assert_error(&r, 400, "BAD_REQUEST");
    assert_eq!(shown(&c, &cookie, &id)["state"], "paste_code");
    assert!(read_recording(&cli).unwrap().stdin.is_empty());

    // Characters are counted, not bytes.
    let r = send_code(&c, &cookie, &id, &attempt, &"é".repeat(4096));
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn two_devices_send_a_code() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let cookies = [cookie.clone(), sign_in(&c)];
    let (port, origin) = (c.port, common::origin(&c));
    let path = format!("{}/code", sign_in_path(&id));
    let body = json!({ "attempt": attempt, "code": "good" }).to_string();
    let mut statuses: Vec<u16> = std::thread::scope(|s| {
        let sending: Vec<_> = cookies
            .iter()
            .map(|cookie| {
                let headers = [("Cookie", cookie.as_str()), ("Origin", &origin), JSON];
                let (path, body) = (&path, &body);
                s.spawn(move || {
                    let r = common::req(port, "POST", path, &headers, Some(body));
                    if r.status != 204 {
                        assert_error(&r, 409, "SIGN_IN_CHANGED");
                    }
                    r.status
                })
            })
            .collect();
        sending.into_iter().map(|t| t.join().unwrap()).collect()
    });
    statuses.sort();
    assert_eq!(statuses, [204, 409]);
    until(&c, &cookie, &id, "succeeded");
    assert_eq!(read_recording(&cli).unwrap().stdin, ["good"]);
}

#[test]
fn cancelling_ends_the_cli() {
    let (c, cookie) = core();
    let script = CliScript {
        grandchild: true,
        ..claude()
    };
    let (id, cli) = agent(&c, "claude", &script);
    let attempt = waiting(&c, &cookie, &id);
    let recording = read_recording(&cli).unwrap();
    assert_eq!(cancel(&c, &cookie, &id, &attempt).status, 204);
    assert_eq!(
        shown(&c, &cookie, &id),
        ended(&id, &attempt, "cancelled", Value::Null)
    );
    assert_gone(&[recording.pid, recording.grandchild_pid.unwrap()]);
}

#[test]
fn cancelling_what_is_gone() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    assert_eq!(cancel(&c, &cookie, "01NOSUCHAGENT", "x").status, 204);
    assert_eq!(cancel(&c, &cookie, &id, "x").status, 204);
    let attempt = waiting(&c, &cookie, &id);
    assert_eq!(cancel(&c, &cookie, &id, "another").status, 204);
    let r = browser(&c, &cookie, "DELETE", &sign_in_path(&id), None);
    assert_error(&r, 400, "BAD_REQUEST");
    assert_eq!(shown(&c, &cookie, &id)["state"], "paste_code");
    assert!(hub_platform::native().is_alive(read_recording(&cli).unwrap().pid));

    send_code(&c, &cookie, &id, &attempt, "good");
    until(&c, &cookie, &id, "succeeded");
    assert_eq!(cancel(&c, &cookie, &id, &attempt).status, 204);
    assert_eq!(shown(&c, &cookie, &id)["state"], "succeeded");
}

#[test]
fn it_times_out() {
    // Long enough for the fake CLI to have started on a busy machine.
    let (c, cookie) = core_with(|c| c.sign_in_limit = Some(Duration::from_secs(8)));
    let (id, cli) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let pid = read_recording(&cli).unwrap().pid;
    assert_eq!(
        until(&c, &cookie, &id, "timed_out"),
        ended(&id, &attempt, "timed_out", Value::Null)
    );
    assert_gone(&[pid]);
}

#[test]
fn a_result_is_kept_for_a_while() {
    let (c, cookie) = core_with(|c| c.sign_in_keep = Some(Duration::from_secs(3)));
    let (id, _) = agent(&c, "claude", &claude());
    let other_browser = sign_in(&c);
    let attempt = waiting(&c, &cookie, &id);
    cancel(&c, &cookie, &id, &attempt);
    assert_eq!(shown(&c, &other_browser, &id)["state"], "cancelled");
    wait_until("the result to go", || {
        shown(&c, &other_browser, &id).is_null()
    });
}

#[test]
fn only_a_browser_signs_in() {
    let (c, cookie) = core();
    let (id, _) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let bearer = c.bearer();
    let code_path = format!("{}/code", sign_in_path(&id));
    let cancel_path = format!("{}?attempt=another", sign_in_path(&id));
    let start_path = sign_in_path(&id);
    let bad_code = json!({ "attempt": "another", "code": "x" }).to_string();
    let requests = [
        ("GET", LIST, None, 200),
        ("POST", start_path.as_str(), Some("{}"), 200),
        ("POST", code_path.as_str(), Some(bad_code.as_str()), 409),
        ("DELETE", cancel_path.as_str(), None, 204),
    ];
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body, status) in requests {
        let what = format!("{method} {path}");
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            c.req(method, path, &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for auth in [
            vec![token],
            vec![token, ("X-Alweice-Via", "evil")],
            vec![token, VIA, VIA],
        ] {
            let r = send(&auth);
            assert_error(&r, 403, "BROWSER_ONLY");
            assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
        }
        assert_error(&send(&[("Cookie", &locked)]), 423, "LOCKED");
        assert_error(&send(&[]), 401, "UNAUTHORIZED");
        for auth in [vec![token, VIA], vec![("Cookie", cookie.as_str())]] {
            let r = send(&auth);
            assert_eq!(r.status, status, "{what}: {}", r.body);
            assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
        }
    }
    let now = shown(&c, &cookie, &id);
    assert_eq!(
        (&now["state"], &now["attempt"]),
        (&json!("paste_code"), &json!(attempt))
    );
}

#[test]
fn a_lock_does_not_end_it() {
    let (c, cookie) = core();
    let (id, _) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    let r = browser(&c, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&browser(&c, &cookie, "GET", LIST, None), 423, "LOCKED");
    let password = json!({ "password": PASSWORD }).to_string();
    let r = browser(&c, &cookie, "POST", "/api/unlock", Some(&password));
    assert!(r.status < 300, "{}", r.body);
    let now = shown(&c, &cookie, &id);
    assert_eq!(now["state"], "paste_code");
    assert_eq!(now["attempt"], attempt.as_str());
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "good").status, 204);
    until(&c, &cookie, &id, "succeeded");
}

#[test]
fn removing_the_agent_ends_it() {
    let (c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    waiting(&c, &cookie, &id);
    let pid = read_recording(&cli).unwrap().pid;
    let r = with_token(&c, "DELETE", &format!("/api/agents/{id}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(shown(&c, &cookie, &id), Value::Null);
    assert_gone(&[pid]);
    let r = browser(&c, &cookie, "POST", &sign_in_path(&id), Some("{}"));
    assert_error(&r, 404, "NOT_FOUND");
}

#[test]
fn a_restart_ends_it() {
    let (mut c, cookie) = core();
    let (id, cli) = agent(&c, "claude", &claude());
    waiting(&c, &cookie, &id);
    let pid = read_recording(&cli).unwrap().pid;
    let run = browser(&c, &cookie, "GET", LIST, None).json()["run"].clone();
    c.restart();
    assert_gone(&[pid]);
    // The cookie is named after the port, which is another one now.
    let cookie = sign_in(&c);
    let list = browser(&c, &cookie, "GET", LIST, None).json();
    assert_eq!(list["signIns"], json!([]));
    assert_ne!(list["run"], run);
}

#[test]
fn a_machine_where_the_cli_never_ran() {
    let (c, cookie) = core();
    let folder = c.home().join(".claude");
    let (id, _) = agent(&c, "claude", &claude());
    let status =
        || with_token(&c, "GET", "/api/agents", None).json()["agents"][0]["status"].clone();
    assert_eq!(status(), "not_signed_in");
    assert!(!folder.exists());
    let attempt = waiting(&c, &cookie, &id);
    assert!(folder.is_dir());
    fs::write(folder.join(".credentials.json"), "{}").unwrap();
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "good").status, 204);
    until(&c, &cookie, &id, "succeeded");
    assert_eq!(status(), "ok");
}

#[test]
fn a_running_turn_goes_on() {
    let c = live::core();
    // The turn waits for an answer, so it runs for as long as the sign-in takes.
    let mut rest = live::on_prompt(json!([live::request("q1")]));
    rest["answers"] = json!([{"steps": [live::turn_done()]}]);
    live::write_script(&c, live::live(json!({}), rest));
    let cookie = sign_in(&c);
    let (id, _) = agent(&c, "claude", &claude());
    let (mut socket, _) = events(&c);
    let session = live::create(&c, &id, "go");
    while next(&mut socket)["type"] != "session.request" {}

    let attempt = waiting(&c, &cookie, &id);
    assert_eq!(send_code(&c, &cookie, &id, &attempt, "good").status, 204);
    until(&c, &cookie, &id, "succeeded");
    let during = sent(&c, &mut socket);
    assert!(!during.iter().any(|e| e["type"] == "session.turn_ended"));

    let path = format!(
        "/api/sessions/{}/requests/g1-q1",
        session["id"].as_str().unwrap()
    );
    let r = with_token(&c, "POST", &path, Some(r#"{"optionId":"allow"}"#));
    assert!(r.status < 300, "{}", r.body);
    loop {
        let event = next(&mut socket);
        if event["type"] == "session.turn_ended" {
            assert_eq!(event["data"]["reason"], "done");
            break;
        }
    }
}

#[test]
fn nothing_secret_is_kept() {
    let (c, cookie) = core();
    let (mut socket, _) = events(&c);
    let (id, _) = agent(&c, "claude", &claude());
    for (code, state) in [
        (Some("good#c0de-Kp93xT"), "succeeded"),
        (Some("bad#c0de-Jm27yR"), "failed"),
        (None, "cancelled"),
    ] {
        let attempt = waiting(&c, &cookie, &id);
        let r = match code {
            Some(code) => send_code(&c, &cookie, &id, &attempt, code),
            None => cancel(&c, &cookie, &id, &attempt),
        };
        assert_eq!(r.status, 204, "{}", r.body);
        until(&c, &cookie, &id, state);
    }
    let done = c.dir.path().join("done");
    fs::write(&done, "").unwrap();
    let (codex, _) = agent(&c, "codex", &codex(&done));
    start(&c, &cookie, &codex);
    until(&c, &cookie, &codex, "succeeded");

    let events = sent(&c, &mut socket);
    assert!(events.iter().any(|e| e["type"] == "agent.account"));
    assert_nowhere(
        &c,
        &events,
        &[
            CLAUDE_URL,
            "Zq81vLw3",
            "c0de-Kp93xT",
            "c0de-Jm27yR",
            SECRET_ERR,
            SECRET_OUT,
            CODEX_URL,
            CODEX_CODE,
        ],
    );
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    let lines: Vec<&str> = log
        .lines()
        .filter(|l| l.contains(&format!("sign-in {id}")))
        .map(|l| l.split_once(&id).unwrap().1.trim())
        .collect();
    assert_eq!(
        lines,
        [
            "started",
            "succeeded",
            "started",
            "failed: code_rejected",
            "started",
            "cancelled"
        ]
    );
}

#[test]
fn the_new_account_is_told() {
    let (c, cookie) = core_with(|c| c.sign_in_limit = Some(Duration::from_secs(8)));
    let (mut socket, _) = events(&c);
    let (id, _) = agent(&c, "claude", &claude());
    let attempt = waiting(&c, &cookie, &id);
    send_code(&c, &cookie, &id, &attempt, "good");
    let told = until_told(&mut socket).pop().unwrap();
    assert_eq!(shown(&c, &cookie, &id)["state"], "succeeded");
    assert_eq!(told["session"], Value::Null);
    assert_eq!(told["data"], json!({ "agentId": id }));

    let attempt = waiting(&c, &cookie, &id);
    send_code(&c, &cookie, &id, &attempt, "bad");
    until(&c, &cookie, &id, "failed");
    let attempt = waiting(&c, &cookie, &id);
    cancel(&c, &cookie, &id, &attempt);
    until(&c, &cookie, &id, "cancelled");
    waiting(&c, &cookie, &id);
    until(&c, &cookie, &id, "timed_out");
    let events = sent(&c, &mut socket);
    assert!(
        !events.iter().any(|e| e["type"] == "agent.account"),
        "{events:?}"
    );
}

/// Two cores, the second one machine `m1` of the first, which hears its events: the first, a
/// browser's cookie for it, and the second.
fn two_machines() -> (TestCore, String, TestCore) {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    wait_until("the machine's events", || {
        a.relay().runs().contains_key("m1")
    });
    (a, cookie, b)
}

/// Signs `agent` of machine `m1` in from a browser of `a`, with `code`.
fn sign_in_there(a: &TestCore, cookie: &str, agent: &str, code: &str) {
    let there = |path: &str| path.replacen("/api/", "/api/machines/m1/api/", 1);
    let find = |state: &str| {
        let mut found = Value::Null;
        wait_until(state, || {
            let r = browser(a, cookie, "GET", &there(LIST), None);
            assert_eq!(r.status, 200, "{}", r.body);
            assert_eq!(r.all("cache-control"), ["no-store"]);
            found = r.json()["signIns"][0].clone();
            found["state"] == state
        });
        found
    };
    let path = there(&sign_in_path(agent));
    let r = browser(a, cookie, "POST", &path, Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["state"], "starting");
    let waiting = find("paste_code");
    assert_eq!(waiting["url"], CLAUDE_URL);
    assert_eq!(waiting["agentId"], agent);
    let body = json!({ "attempt": waiting["attempt"], "code": code }).to_string();
    let r = browser(a, cookie, "POST", &format!("{path}/code"), Some(&body));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(
        find("succeeded"),
        ended(
            agent,
            waiting["attempt"].as_str().unwrap(),
            "succeeded",
            Value::Null
        )
    );
}

#[test]
fn a_remote_agent_signs_in() {
    let (a, cookie, b) = two_machines();
    let (_, here) = agent(&a, "claude", &claude());
    let (id, there) = agent(&b, "claude", &claude());
    let (mut socket, _) = events(&a);
    sign_in_there(&a, &cookie, &id, "good#code");
    assert_eq!(read_recording(&there).unwrap().stdin, ["good#code"]);
    assert!(read_recording(&here).is_err(), "this machine's CLI ran");
    let told = until_told(&mut socket).pop().unwrap();
    assert_eq!(told["machine"], "m1");
    assert_eq!(told["data"], json!({ "agentId": id }));
}

#[test]
fn only_a_browser_reaches_a_remote_sign_in() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for rest in ["agents/x/sign%2Din", "%61gents/sign-ins"] {
        let r = with_token(&a, "GET", &format!("/api/machines/m1/api/{rest}"), None);
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert!(!remote.seen().iter().any(|s| s.path.contains("sign")));
    for (method, path, body) in [
        ("GET", "/api/agents/sign-ins", None),
        ("POST", "/api/agents/x/sign-in", Some("{}")),
        ("POST", "/api/agents/x/sign-in/code", Some("{}")),
        ("DELETE", "/api/agents/x/sign-in", None),
    ] {
        let sent = path.replacen("/api/", "/api/machines/m1/api/", 1) + "?attempt=y";
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            a.req(method, &sent, &headers, body)
        };
        let seen = || {
            let mut seen = remote.seen_at(path);
            seen.retain(|s| s.method == method);
            seen
        };
        for auth in [
            vec![("Authorization", bearer.as_str())],
            vec![("Authorization", bearer.as_str()), VIA],
        ] {
            assert_error(&send(&auth), 403, "BROWSER_ONLY");
        }
        assert!(seen().is_empty(), "{method} {path}");
        for auth in [
            vec![("Cookie", cookie.as_str())],
            vec![("Cookie", cookie.as_str()), ("X-Alweice-Via", "evil")],
        ] {
            let r = send(&auth);
            assert_eq!(r.status, 200, "{method} {path}: {}", r.body);
        }
        let seen = seen();
        assert_eq!(seen.len(), 2, "{method} {path}");
        for request in seen {
            let via: Vec<&str> = request
                .headers
                .iter()
                .filter(|(k, _)| k == "x-alweice-via")
                .map(|(_, v)| v.as_str())
                .collect();
            assert_eq!(via, ["browser"], "{method} {path}");
            assert_eq!(request.query.as_deref(), Some("attempt=y"));
            assert_eq!(request.header("cookie"), None);
        }
    }
}

#[test]
fn nothing_secret_is_kept_on_either_side() {
    let (a, cookie, b) = two_machines();
    let (id, _) = agent(&b, "claude", &claude());
    let sockets = [events(&a).0, events(&b).0];
    sign_in_there(&a, &cookie, &id, "good#c0de-Kp93xT");
    for (core, mut socket) in [&a, &b].into_iter().zip(sockets) {
        let mut events = until_told(&mut socket);
        events.extend(sent(core, &mut socket));
        assert_nowhere(
            core,
            &events,
            &[
                CLAUDE_URL,
                "Zq81vLw3",
                "c0de-Kp93xT",
                SECRET_ERR,
                SECRET_OUT,
            ],
        );
    }
}
