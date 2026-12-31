#![cfg(feature = "testing")]

mod common;

use std::time::Duration;

use common::machines::{CONNECT_WITHIN, eventually, listens, rig};
use hub_machines::machines::{MachineState, Reason};
use hub_ssh::testing::Account;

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
