use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub use hub_sessions::testing::quota::*;
use serde_json::{Value, json};

use super::live::{core_with, create, live, on_prompt, turn_done, wait_until, write_script};
use super::{Socket, TestCore, next, origin, sign_in, try_connect};

pub fn quota_script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("quotas.json")
}

pub fn write_quotas(c: &TestCore, script: Value) {
    fs::write(quota_script_path(c), script.to_string()).unwrap();
}

pub fn quota_core(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    core_with(|c| {
        write_script(c, live(json!({}), on_prompt(json!([turn_done()]))));
        write_quotas(c, json!({}));
        c.quota_script = Some(quota_script_path(c));
        c.quota_idle = Some(Duration::from_secs(3600));
        configure(c);
    })
}

pub fn browser(c: &TestCore) -> Socket {
    let cookie = sign_in(c);
    let origin = origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

pub fn cli(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

pub fn quota_lines(c: &TestCore) -> Vec<String> {
    fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(" INFO quota ").map(|(_, rest)| rest))
        .map(|rest| format!("quota {rest}"))
        .collect()
}

pub fn wait_lines(c: &TestCore, n: usize) -> Vec<String> {
    wait_until(&format!("{n} quota lines"), || quota_lines(c).len() >= n);
    quota_lines(c)
}

pub fn idle_lines(c: &TestCore) -> usize {
    quota_lines(c)
        .iter()
        .filter(|l| l.split(' ').nth(3) == Some("idle"))
        .count()
}

pub fn first_session(c: &TestCore, agent_id: &str) -> Value {
    let session = create(c, agent_id, "hi");
    wait_until("the agent to be tracked", || entry(c, agent_id).is_some());
    session
}
