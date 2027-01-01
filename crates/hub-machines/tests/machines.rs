#![cfg(feature = "testing")]

mod common;

use std::process::Command;
use std::time::Duration;

use common::machines::{CONNECT_WITHIN, browser, eventually, listens, rig};
use common::sign_in;
use hub_machines::machines::{MachineState, Reason, ScriptState};
use hub_platform::find_executable;
use hub_ssh::testing::Account;
use serde_json::json;

#[test]
fn the_forward_starts_a_stopped_remote_core_and_leaves_nothing_behind() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.sh("~/.alweice-hub/bin/alweice-hub stop");
    assert_eq!(r.sshd.hub_status(Account::Key)["running"], false);
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let status = r.sshd.hub_status(Account::Key);
    assert_eq!(status["running"], true, "{status}");
    let hub_id = status["hubId"].as_str().unwrap().to_string();
    assert_eq!(r.db_hub_id("m"), (Some(hub_id.clone()), hub_id));
    assert!(r.remote_cat());

    r.disconnect("m", Reason::Disconnected);
    assert_eq!(r.view("m").reason, Some(Reason::Disconnected));
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());

    r.connect("m");
    assert_eq!(r.view("m").state, MachineState::Connected);
    let port = r.local_port("m");
    assert!(r.remote_cat());
    r.c.machines().remove(&"m".to_string());
    assert!(r.c.machines().list().is_empty());
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());
    eventually(Duration::from_secs(10), "the forward's port closed", || {
        !listens(port)
    });
}

#[test]
fn a_script_brings_back_a_machine_that_cannot_be_reached() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    let container = r.sshd.id().to_string();
    let paused = Command::new("docker").args(["pause", &container]).status();
    assert!(paused.unwrap().success());
    r.c.restart();
    r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);

    let (vpn, runs) = (r.c.dir.path().join("vpn.sh"), r.c.dir.path().join("runs"));
    let script = "echo ran >> \"$1\"\ndocker unpause \"$2\"\n";
    std::fs::write(&vpn, script).unwrap();
    let (vpn, file) = (vpn.display(), runs.display());
    let sh = find_executable("sh", std::env::var_os("PATH").as_deref()).unwrap();
    let sh = sh.display();
    let command = format!("\"{sh}\" \"{vpn}\" \"{file}\" {container}");
    r.c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&r.c);
    let body = json!({ "script": command }).to_string();
    let set = browser(&r.c, &cookie, "PUT", "/api/machines/m/script", Some(&body));
    assert_eq!(set.status, 200, "{}", set.body);

    let connect = "/api/machines/m/connect";
    let asked = browser(&r.c, &cookie, "POST", connect, Some("{}"));
    assert_eq!(asked.status, 202, "{}", asked.body);
    let view = r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(view.script, Some(ScriptState::Set));
    assert_eq!(std::fs::read_to_string(&runs).unwrap(), "ran\n");
}
