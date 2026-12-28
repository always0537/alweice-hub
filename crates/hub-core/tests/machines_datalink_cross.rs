//! The data link of a remote machine (PRD-39, ADR-39-1), down to the files of the remote. It needs
//! `HUB_TEST_SSHD_IMAGE` and a Linux `alweice-hub` for the container (`Sshd::linux_exe`), so it runs
//! on Linux only.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::machines::{CONNECT_WITHIN, eventually, listens, rig};
use hub_core::machines::{MachineState, Reason};

#[test]
fn the_client_goes_through_the_data_link_with_the_machines_token() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let (status, body, port) =
        r.c.data_request("m", "GET", "/api/files/list?path=~", None)
            .unwrap();
    // The remote's files are a browser's only: 200 says the token and the mark went out.
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_ne!(port, r.local_port("m"));
    assert!(listens(port));
    r.disconnect("m", Reason::Disconnected);
    eventually(
        Duration::from_secs(10),
        "the data link's port closed",
        || !listens(port),
    );
}
