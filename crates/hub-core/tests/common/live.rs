//! Live sessions over HTTP: a core whose agents all run on the script driver
//! (`TestCore::session_script`), the script's `live` part, and its call log.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

use super::{JSON, Resp, TestCore};

pub const PASSWORD: &str = "pw-Kq7!zR2w";

/// The agent's id of a new session (`live.start.agentSessionId`).
pub const AS: &str = "aaaaaaaa-0000-4000-8000-000000000001";

/// A core with a password, a signed-in `~/.claude` (an empty `.credentials.json`), a
/// signed-out `~/.claude-off`, a `claude` CLI, a `work` folder, and the script driver reading
/// `script.json` (holding [`live`] with no rules). `configure` may change the core before it
/// is served again with the script.
pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    let mut c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let claude = c.home().join(".claude");
    fs::create_dir_all(&claude).unwrap();
    fs::write(claude.join(".credentials.json"), "").unwrap();
    fs::create_dir(c.home().join(".claude-off")).unwrap();
    write_fake_cli(&c.bin(), "claude", "1.0 (Claude Code)").unwrap();
    fs::create_dir(work(&c)).unwrap();
    write_script(&c, live(json!({}), json!({})));
    c.session_script = Some(script_path(&c));
    configure(&mut c);
    c.restart();
    c
}

pub fn core() -> TestCore {
    core_with(|_| {})
}

pub fn script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.json")
}

pub fn log_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.log")
}

/// Writes the script, with `log` pointing at [`log_path`].
pub fn write_script(c: &TestCore, mut script: Value) {
    script["log"] = json!(log_path(c));
    fs::write(script_path(c), script.to_string()).unwrap();
}

/// The calls the script driver logged, in order.
pub fn calls(c: &TestCore) -> Vec<Value> {
    fs::read_to_string(log_path(c))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The names of the calls the script driver logged, in order.
pub fn call_names(c: &TestCore) -> Vec<String> {
    calls(c)
        .iter()
        .map(|v| v["call"].as_str().unwrap().to_string())
        .collect()
}

pub fn models() -> Value {
    json!([{"id": "default", "name": "Default"}, {"id": "fast", "name": "Fast"}])
}

pub fn modes() -> Value {
    json!([{"id": "default", "name": "Ask"}, {"id": "plan", "name": "Plan"}])
}

/// A script with a `live` part: `start` with models and modes and `start_extra` merged in, and
/// the rest of `live` from `rest`.
pub fn live(start_extra: Value, rest: Value) -> Value {
    let mut start = json!({
        "agentSessionId": AS,
        "models": models(), "model": "default",
        "modes": modes(), "mode": "default",
    });
    for (k, v) in start_extra.as_object().unwrap() {
        start[k] = v.clone();
    }
    let mut live = json!({ "start": start });
    for (k, v) in rest.as_object().unwrap() {
        live[k] = v.clone();
    }
    json!({ "live": live })
}

/// The steps of every prompt.
pub fn on_prompt(steps: Value) -> Value {
    json!({ "prompts": [{ "steps": steps }] })
}

pub fn ev(kind: &str, data: Value) -> Value {
    json!({ "type": kind, "data": data })
}

pub fn delay(ms: u64) -> Value {
    json!({ "delayMs": ms })
}

/// A permission request with the options `allow` and `deny`.
pub fn request(id: &str) -> Value {
    ev(
        "request",
        json!({"requestId": id, "kind": "permission", "title": "Run cargo test", "body": null,
               "options": [{"id": "allow", "label": "Allow"}, {"id": "deny", "label": "Deny"}]}),
    )
}

pub fn turn_done() -> Value {
    ev("turn_ended", json!({"reason": "done"}))
}

pub fn work(c: &TestCore) -> PathBuf {
    c.dir.path().join("work")
}

pub fn work_text(c: &TestCore) -> String {
    work(c).display().to_string()
}

pub fn get(c: &TestCore, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

/// Sends with the token, as one other Hub would: it remembers the launch each start gives and
/// shows it with every later request about that session.
pub fn send(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    let (bearer, launch) = (c.bearer(), launch_for(path));
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    if let Some(launch) = &launch {
        headers.push((LAUNCH, launch));
    }
    let r = c.req(method, path, &headers, body);
    remember_launch(&r);
    r
}

const LAUNCH: &str = "x-alweice-launch";

/// The launches given in this process, by session. The ids are ULIDs: no two cores share one.
static LAUNCHES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// The launch remembered for the session `path` is about.
pub fn launch_for(path: &str) -> Option<String> {
    let id = path.strip_prefix("/api/sessions/")?.split('/').next()?;
    let launches = LAUNCHES.lock().unwrap_or_else(PoisonError::into_inner);
    launches.as_ref()?.get(id).cloned()
}

/// Remembers the launch `r` gives, if any.
pub fn remember_launch(r: &Resp) {
    if let Some((id, launch)) = r.header(LAUNCH).and_then(|v| v.split_once(':')) {
        LAUNCHES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default()
            .insert(id.to_string(), launch.to_string());
    }
}

pub fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
    assert_eq!(
        r.header("content-type"),
        Some("application/json"),
        "{}",
        r.body
    );
}

/// Adds a Claude Code agent; `dir: None` is `~/.claude`. Returns its id.
pub fn add_agent(c: &TestCore, dir: Option<&str>, name: &str) -> String {
    let body = json!({ "kind": "claude", "dir": dir, "name": name }).to_string();
    let r = send(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

pub fn create_body(agent_id: &str, cwd: &str, text: &str) -> String {
    json!({ "agentId": agent_id, "cwd": cwd, "text": text }).to_string()
}

/// Starts a session in the work folder; returns it.
pub fn create(c: &TestCore, agent_id: &str, text: &str) -> Value {
    let body = create_body(agent_id, &work_text(c), text);
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

/// The sessions of `GET /api/sessions`.
pub fn list(c: &TestCore) -> Vec<Value> {
    let r = get(c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["sessions"].as_array().unwrap().clone()
}

/// `GET /api/sessions/{id}/items`.
pub fn items(c: &TestCore, id: &str) -> Value {
    let r = get(c, &format!("/api/sessions/{id}/items"));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// Asks `check` every 20 ms until it holds; fails the test after 20 seconds.
pub fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
