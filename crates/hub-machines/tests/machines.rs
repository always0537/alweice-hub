//! The connections to remote machines against the sshd container (`hub_ssh::testing`): the core
//! connects every machine when it starts, keeps the remote core running through its forward,
//! and takes a machine offline when the forward ends, without trying again by itself. Needs
//! `HUB_TEST_SSHD_IMAGE`; the tests with a remote hub ("two cores") also need a Linux
//! `alweice-hub` for the container (`Sshd::linux_exe`), so they run on Linux only.

#![cfg(feature = "testing")]

mod common;

use std::time::{Duration, Instant};

use common::machines::{
    CONNECT_WITHIN, OFFLINE_WITHIN, Rig, eventually, free_port, listens, rig, state_events,
    states_of, with_token,
};
use common::{next, req, try_connect};
use hub_machines::machines::{MachineState, Reason, Route};
use hub_ssh::testing::Account;
use serde_json::Value;

#[test]
fn the_core_connects_every_machine_at_once_when_it_starts() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("up");
    let nobody = format!("keyuser@127.0.0.1:{}", free_port());
    r.insert("down", &nobody, "alweice-down", None);
    r.c.restart();

    let events = state_events(&r.c, |events| {
        let ended = |id| {
            states_of(events, id)
                .last()
                .is_some_and(|s| *s != "connecting")
        };
        ended("up") && ended("down")
    });
    // Both started before either ended.
    let first_end = events
        .iter()
        .position(|e| e["data"]["state"] != "connecting")
        .unwrap();
    assert_eq!(first_end, 2, "{events:#?}");
    assert_eq!(states_of(&events, "up"), ["connecting", "connected"]);
    assert_eq!(states_of(&events, "down"), ["connecting", "offline"]);
    let connected = events
        .iter()
        .find(|e| e["data"]["id"] == "up" && e["data"]["state"] == "connected")
        .unwrap();
    assert_eq!(connected["machine"], "local");
    assert_eq!(connected["session"], Value::Null);
    assert_eq!(connected["type"], "machine.state");
    assert!(connected["seq"].as_u64().unwrap() > 0);
    let data = connected["data"].as_object().unwrap();
    let mut keys: Vec<&str> = data.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "actions",
            "compatible",
            "features",
            "id",
            "reason",
            "remoteApi",
            "remoteVersion",
            "state",
            "warnings"
        ]
    );
    assert_eq!(data["compatible"], true);

    let up = r.view("up");
    assert_eq!(up.state, MachineState::Connected);
    assert!(up.compatible);
    assert_eq!(up.remote_api, Some(hub_base::API_VERSION));
    assert!(up.remote_version.is_some());
    let down = r.view("down");
    assert_eq!(
        (down.state, down.reason),
        (MachineState::Offline, Some(Reason::Unreachable))
    );

    // The route reaches the remote core.
    let Route::Up { base, host, token } = r.route("up") else {
        panic!("{:?}", r.route("up"));
    };
    assert!(base.starts_with("http://127.0.0.1:"), "{base}");
    let remote_port = r.sshd.hub_status(Account::Key)["port"].as_u64().unwrap();
    assert_eq!(host, format!("127.0.0.1:{remote_port}"));
    let bearer = format!("Bearer {token}");
    let resp = req(
        r.local_port("up"),
        "GET",
        "/api/hub",
        &[("Host", &host), ("Authorization", &bearer)],
        None,
    );
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert_eq!(resp.json()["api"], hub_base::API_VERSION);
}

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
    // Read once the remote core ran: the stopped one reported none.
    let hub_id = status["hubId"].as_str().unwrap().to_string();
    assert_eq!(r.db_hub_id("m"), (Some(hub_id.clone()), hub_id));
    assert!(r.remote_cat());

    // Disconnecting ends the remote shell that waited.
    r.disconnect("m", Reason::Disconnected);
    assert_eq!(r.view("m").reason, Some(Reason::Disconnected));
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());

    // So does removing.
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
fn a_remote_core_that_does_not_start_is_start_failed() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let status = r.sshd.hub_status(Account::Key);
    r.sh("~/.alweice-hub/bin/alweice-hub stop");
    // `start` does nothing; `status --json` answers as before.
    let fake = format!(
        "#!/bin/sh\nif [ \"$1\" = status ]; then echo '{}'; fi\nexit 0\n",
        serde_json::json!({"version": status["version"], "api": status["api"],
                           "running": false, "port": status["port"], "linger": null,
                           "hubId": null, "boundToSession": false})
    );
    r.sh(&format!(
        "cat > ~/.alweice-hub/bin/alweice-hub <<'EOF'\n{fake}EOF\nchmod 755 ~/.alweice-hub/bin/alweice-hub"
    ));
    r.add_container("m");
    r.c.hooks_mut().remote_start_wait = Some(Duration::from_secs(3));
    let started = Instant::now();
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(view.reason, Some(Reason::StartFailed), "{}", r.log());
    assert!(started.elapsed() >= Duration::from_secs(3));
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());
}

#[test]
fn a_lost_connection_stays_offline_until_connected_again() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let logins = r.logins();

    r.sshd.disconnect_network();
    let view = r.wait_state("m", MachineState::Offline, OFFLINE_WITHIN);
    assert_eq!(view.reason, Some(Reason::Disconnected));
    assert_eq!(r.route("m"), Route::Offline);

    r.sshd.reconnect_network();
    // A fixed wait on purpose: this checks that nothing happens in that time, and neither ssh
    // nor the container has a clock the test could move.
    std::thread::sleep(Duration::from_secs(20));
    assert_eq!(r.logins(), logins, "the core logged in again by itself");
    assert_eq!(r.view("m").state, MachineState::Offline);

    let seen = state_events(&r.c, |events| states_of(events, "m").contains(&"offline")).len();
    r.connect("m");
    assert_eq!(r.view("m").state, MachineState::Connected);
    let events = state_events(&r.c, |events| events.len() >= seen + 2);
    assert_eq!(states_of(&events[seen..], "m"), ["connecting", "connected"]);
}

#[test]
fn refused_keys_are_auth_failed() {
    let Some(mut r) = rig(false) else {
        return;
    };
    r.add_container("m");
    r.sshd.remove_authorized_keys(Account::Key);
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(
        (view.reason, view.actions),
        (Some(Reason::AuthFailed), vec!["password".to_string()])
    );
}

#[test]
fn a_changed_host_key_is_host_key_changed() {
    let Some(mut r) = rig(false) else {
        return;
    };
    r.add_container("m");
    r.sshd.replace_host_key();
    let logins = r.logins();
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(
        (view.reason, view.actions),
        (
            Some(Reason::HostKeyChanged),
            vec!["accept_host_key".to_string()]
        )
    );
    assert_eq!(r.logins(), logins);
}

#[test]
fn a_purged_remote_hub_is_hub_missing() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.sh("~/.alweice-hub/bin/alweice-hub uninstall --purge");
    r.add_container("m");
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(
        (view.reason, view.actions),
        (Some(Reason::HubMissing), vec!["redeploy".to_string()])
    );
}

#[test]
fn refresh_token_reads_the_restarted_remote_cores_token() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let Route::Up { token: before, .. } = r.route("m") else {
        panic!("not up");
    };
    let run = || r.c.relay().runs().get("m").cloned();
    eventually(CONNECT_WITHIN, "m relayed", || run().is_some());
    let old_run = run();
    r.sh("~/.alweice-hub/bin/alweice-hub restart");
    let file = r.sh("cat ~/.alweice-hub/token").trim().to_string();
    assert_ne!(file, before);
    let machines = r.c.machines();
    assert!(r.c.rt.block_on(machines.refresh_token(&"m".to_string())));
    let Route::Up { token, .. } = r.route("m") else {
        panic!("not up");
    };
    assert_eq!(token, file);

    // A relay still turned away with the old token reads the file too, and takes the machine
    // offline when it is gone.
    eventually(CONNECT_WITHIN, "m relayed again", || {
        run().is_some_and(|now| Some(now) != old_run)
    });
    r.sh("rm ~/.alweice-hub/token");
    assert!(!r.c.rt.block_on(machines.refresh_token(&"m".to_string())));
    assert_eq!(r.view("m").state, MachineState::Connected, "{}", r.log());
}

#[test]
fn a_reinstalled_remote_hub_gets_its_new_id_recorded() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let old = r.sshd.hub_status(Account::Key)["hubId"]
        .as_str()
        .unwrap()
        .to_string();
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(r.db_hub_id("m"), (Some(old.clone()), old.clone()));

    r.sh("~/.alweice-hub/bin/alweice-hub uninstall --purge");
    let new = r.sshd.install_hub(Account::Key)["hubId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(new, old);
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(r.db_hub_id("m"), (Some(new.clone()), new));
}

#[test]
fn hub_missing_by_hand_ends_the_forward() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let port = r.local_port("m");
    r.disconnect("m", Reason::HubMissing);
    let view = r.view("m");
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HubMissing))
    );
    assert!(!listens(port));
}

#[test]
fn stopping_the_core_ends_the_forwards() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let port = r.local_port("m");
    assert!(listens(port));
    let Rig { c, sshd } = r;
    drop(c);
    assert!(!listens(port));
    eventually(Duration::from_secs(10), "no remote cat", || {
        !sshd
            .exec(Account::Key, "pgrep -u keyuser -x cat")
            .status
            .success()
    });
}

#[test]
fn a_remote_core_stopped_while_connected_is_offline_until_connected_again() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    eventually(CONNECT_WITHIN, "m relayed", || {
        r.c.relay().runs().contains_key("m")
    });
    let seen = state_events(&r.c, |events| states_of(events, "m").contains(&"connected")).len();

    // The forward stays up: its remote command only waits for its stdin.
    let stopped = Instant::now();
    r.sh("~/.alweice-hub/bin/alweice-hub stop");
    let events = state_events(&r.c, |events| events.len() > seen);
    assert!(
        stopped.elapsed() < OFFLINE_WITHIN,
        "{:?}",
        stopped.elapsed()
    );
    let offline = &events[seen]["data"];
    assert_eq!(
        (offline["id"].as_str(), offline["state"].as_str()),
        (Some("m"), Some("offline")),
        "{offline}"
    );
    assert_eq!(offline["reason"], "disconnected", "{}", r.log());
    assert_eq!(r.route("m"), Route::Offline);
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());
    assert_eq!(r.sshd.hub_status(Account::Key)["running"], false);

    // Connecting starts the remote core again.
    r.connect("m");
    assert_eq!(r.view("m").state, MachineState::Connected, "{}", r.log());
    assert_eq!(r.sshd.hub_status(Account::Key)["running"], true);
    let events = state_events(&r.c, |events| events.len() >= seen + 3);
    assert_eq!(
        states_of(&events[seen..], "m"),
        ["offline", "connecting", "connected"]
    );
}

#[test]
fn a_hub_installed_again_by_hand_while_connected_is_read_again() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let old = r.sshd.hub_status(Account::Key)["hubId"]
        .as_str()
        .unwrap()
        .to_string();
    r.add_container("m");
    r.c.restart();
    let before = r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_ne!(before.remote_version.as_deref(), Some("0.0.3"));
    let mut socket = try_connect(&r.c, "since=0", &[("Authorization", &r.c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    // Said once the relay has the remote core's first `hello`.
    loop {
        let event = next(&mut socket);
        if event["type"] == "machine.resync" && event["data"]["id"] == "m" {
            break;
        }
    }
    // Purged and installed again as another version (`install` takes the test build's
    // version sidecar along): a new core, token and hub id on the same port, the forward
    // still up. Each step bounded, its output in a file (a core it starts keeps no pipe of
    // this session open): one that fails or hangs says what it printed.
    let step = |script: &str| {
        r.sh(&format!(
            "cd ~ && (timeout 60 {script}) >/tmp/step.log 2>&1 </dev/null \
             || {{ cat /tmp/step.log; exit 1; }}"
        ))
    };
    r.sh("cp ~/.alweice-hub/bin/alweice-hub /tmp/hub-again \
         && printf 0.0.3 > /tmp/hub-again.test-version");
    step("~/.alweice-hub/bin/alweice-hub uninstall --purge");
    step("/tmp/hub-again install");
    let new = r.sshd.hub_status(Account::Key)["hubId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(new, old);
    eventually(CONNECT_WITHIN, "the new version is shown", || {
        r.view("m").remote_version.as_deref() == Some("0.0.3")
    });
    // Seen as it went: the machine stayed connected.
    let mut states = Vec::new();
    loop {
        let event = next(&mut socket);
        if event["type"] == "machine.state" && event["data"]["id"] == "m" {
            states.push(event["data"]["state"].clone());
            if event["data"]["remoteVersion"] == "0.0.3" {
                break;
            }
        }
    }
    assert!(states.iter().all(|s| s == "connected"), "{states:?}");
    assert_eq!(r.view("m").state, MachineState::Connected);
    assert_eq!(r.db_hub_id("m"), (Some(new.clone()), new));
    let resp = with_token(&r.c, "GET", "/api/machines/m/api/hub", None);
    assert_eq!(resp.json()["version"], "0.0.3", "{}", resp.body);
}
