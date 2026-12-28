//! The quota service seen from outside.

use std::fs;
use std::path::Path;
use std::time::Duration;

use hub_base::testing::{Client, Socket, next};
use serde_json::{Value, json};

use super::live::get;

/// How long a test waits to see that something does not happen.
pub const QUIET: Duration = Duration::from_secs(1);

/// The idle interval of the tests of idle reads.
pub const IDLE: Duration = Duration::from_millis(300);

/// A quota with one 5h window used `used_bp`.
pub fn quota(used_bp: u64) -> Value {
    json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
        {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}
    ]}]})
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

/// The entry of `agent_id` in `GET /api/quotas`, if any.
pub fn entry(c: &Client, agent_id: &str) -> Option<Value> {
    let r = get(c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["agentId"] == agent_id)
        .cloned()
}

/// Writes a Claude Code state file (`.claude.json`) signed in as `email`.
pub fn write_email(file: &Path, email: &str) {
    fs::write(
        file,
        json!({ "oauthAccount": { "emailAddress": email } }).to_string(),
    )
    .unwrap();
}
