//! The quota service seen from outside: a core reading every quota from the quota script
//! (`TestCore::quota_script`), its `quota …` log lines, and the sockets that count as a browser
//! for it or not.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::live::{core_with, create, get, live, on_prompt, turn_done, wait_until, write_script};
use super::{Socket, TestCore, next, origin, sign_in, try_connect};

/// How long a test waits to see that something does not happen.
pub const QUIET: Duration = Duration::from_secs(1);

/// The idle interval of the tests of idle reads.
pub const IDLE: Duration = Duration::from_millis(300);

pub fn quota_script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("quotas.json")
}

/// Writes the quota script.
pub fn write_quotas(c: &TestCore, script: Value) {
    fs::write(quota_script_path(c), script.to_string()).unwrap();
}

/// [`core_with`] reading quotas from the quota script (empty at first), idle reads an hour
/// apart, and every prompt ending its turn at once.
pub fn quota_core(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    core_with(|c| {
        write_script(c, live(json!({}), on_prompt(json!([turn_done()]))));
        write_quotas(c, json!({}));
        c.quota_script = Some(quota_script_path(c));
        c.quota_idle = Some(Duration::from_secs(3600));
        configure(c);
    })
}

/// A quota with one 5h window used `used_bp`.
pub fn quota(used_bp: u64) -> Value {
    json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
        {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}
    ]}]})
}

/// Connects to the event socket as a browser (with a new sign-in); its `hello` read.
pub fn browser(c: &TestCore) -> Socket {
    let cookie = sign_in(c);
    let origin = origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Connects to the event socket with the CLI's token; its `hello` read.
pub fn cli(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Closes the socket and waits a little for the core to count it gone.
pub fn close(mut socket: Socket) {
    let _ = socket.close(None);
    while socket.read().is_ok() {}
    std::thread::sleep(Duration::from_millis(300));
}

/// The messages up to and including the first for which `pick` holds.
pub fn until(socket: &mut Socket, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(socket);
        let done = pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// The `quota …` lines of the core's log, without their time and level.
pub fn quota_lines(c: &TestCore) -> Vec<String> {
    fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(" INFO quota ").map(|(_, rest)| rest))
        .map(|rest| format!("quota {rest}"))
        .collect()
}

/// Waits until the log has `n` `quota` lines; they.
pub fn wait_lines(c: &TestCore, n: usize) -> Vec<String> {
    wait_until(&format!("{n} quota lines"), || quota_lines(c).len() >= n);
    quota_lines(c)
}

/// The number of `idle` lines in the log.
pub fn idle_lines(c: &TestCore) -> usize {
    quota_lines(c)
        .iter()
        .filter(|l| l.split(' ').nth(3) == Some("idle"))
        .count()
}

/// The entry of `agent_id` in `GET /api/quotas`, if any.
pub fn entry(c: &TestCore, agent_id: &str) -> Option<Value> {
    let r = get(c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["agentId"] == agent_id)
        .cloned()
}

/// Starts a session of `agent_id` and waits until the quota service tracks the agent.
pub fn first_session(c: &TestCore, agent_id: &str) -> Value {
    let session = create(c, agent_id, "hi");
    wait_until("the agent to be tracked", || entry(c, agent_id).is_some());
    session
}

/// Writes a Claude Code state file (`.claude.json`) signed in as `email`.
pub fn write_email(file: &Path, email: &str) {
    fs::write(
        file,
        json!({ "oauthAccount": { "emailAddress": email } }).to_string(),
    )
    .unwrap();
}
