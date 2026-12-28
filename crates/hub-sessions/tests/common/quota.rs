//! The quota service seen from outside: a core reading every quota from the quota script
//! (`Hooks::quota_script`) and its `quota …` log lines, and the helpers of
//! `hub_sessions::testing::quota`. No socket counts as a browser here: the tests that need one are
//! in hub-core.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub use hub_sessions::testing::quota::*;
use serde_json::{Value, json};

use super::TestCore;
use super::live::{core_with, create, live, on_prompt, turn_done, wait_until, write_script};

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
        c.hooks_mut().quota_script = Some(quota_script_path(c));
        c.hooks_mut().quota_idle = Some(Duration::from_secs(3600));
        configure(c);
    })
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

/// Starts a session of `agent_id` and waits until the quota service tracks the agent.
pub fn first_session(c: &TestCore, agent_id: &str) -> Value {
    let session = create(c, agent_id, "hi");
    wait_until("the agent to be tracked", || entry(c, agent_id).is_some());
    session
}
