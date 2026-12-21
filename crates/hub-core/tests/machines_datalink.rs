//! The data link of each remote machine (PRD-39, ADR-39-1): a second ssh forward, opened and
//! closed with the connection, which the file transfers go through. The container tests need
//! `HUB_TEST_SSHD_IMAGE` and a Linux `alweice-hub` for the container (`Sshd::linux_exe`), so
//! they run on Linux only.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::machines::{CONNECT_WITHIN, eventually, rig};
use hub_core::machines::{MachineState, Reason};

/// How many `cat` `keyuser` runs: each forward's remote command waits in one.
fn remote_cats(r: &common::machines::Rig) -> usize {
    r.sh("pgrep -u keyuser -x cat | wc -l")
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn the_data_link_opens_and_closes_with_the_connection() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(remote_cats(&r), 2, "{}", r.log());

    r.disconnect("m", Reason::Disconnected);
    eventually(Duration::from_secs(10), "no remote cat", || {
        remote_cats(&r) == 0
    });

    r.connect("m");
    assert_eq!(r.view("m").state, MachineState::Connected);
    assert_eq!(remote_cats(&r), 2, "{}", r.log());
    r.c.machines().remove(&"m".to_string());
    eventually(Duration::from_secs(10), "no remote cat", || {
        remote_cats(&r) == 0
    });
}
