#![cfg(feature = "test-hooks")]

mod common;

use std::path::Path;
use std::process::{Command, Stdio};

use common::install_env::real_os;
use common::sessions::{Hub, shown, wait_until};
use common::text;
use tokio::io::{AsyncBufReadExt, BufReader};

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
