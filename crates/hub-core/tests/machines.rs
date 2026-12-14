//! The connections to remote machines against the sshd container (`hub_ssh::testing`): the core
//! connects every machine when it starts, keeps the remote core running through its forward,
//! and takes a machine offline when the forward ends, without trying again by itself. Needs
//! `HUB_TEST_SSHD_IMAGE`; the tests with a remote hub ("two cores") also need a Linux
//! `alweice-hub` for the container (`Sshd::linux_exe`), so they run on Linux only.

#![cfg(feature = "test-hooks")]

mod common;

use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use common::{TestCore, askpass_exe, next, req, try_connect};
use hub_core::machines::{MachineState, MachineView, Reason, Route};
use hub_ssh::testing::{Account, Sshd};
use hub_ssh::{Ssh, parse_target};
use serde_json::Value;

/// How long a connection may take: ssh, the remote core starting, the reads through it.
const CONNECT_WITHIN: Duration = Duration::from_secs(60);
/// How long noticing a lost connection may take (the keepalives give up after about 12 s).
const OFFLINE_WITHIN: Duration = Duration::from_secs(15);

struct Rig {
    c: TestCore,
    sshd: Sshd,
}

/// A core and a container; `None` (said why) when the container tests cannot run here.
/// `remote_hub`: the container gets an `alweice-hub` installed for `keyuser`.
fn rig(remote_hub: bool) -> Option<Rig> {
    if remote_hub && Sshd::linux_exe().is_none() {
        eprintln!("skipped: no Linux alweice-hub for the container");
        return None;
    }
    let sshd = Sshd::start()?;
    if remote_hub {
        sshd.install_hub(Account::Key);
    }
    let mut c = TestCore::start(&[]);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.ssh_config = Some(config);
    Some(Rig { c, sshd })
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn listens(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_ok()
}

/// Polls `check` until it is true; panics after `within`.
fn eventually(within: Duration, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !check() {
        assert!(Instant::now() < deadline, "not within {within:?}: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

impl Rig {
    fn ssh(&self) -> Ssh {
        Ssh::new(self.c.data_dir(), askpass_exe())
            .with_config_file(self.c.ssh_config.clone().unwrap())
    }

    /// Puts the container's host key in the hub's `known_hosts` and the client key in place as
    /// the hub's own, then adds a `machines` row for `keyuser`. Takes effect on `restart()`.
    fn add_container(&self, id: &str) {
        self.sshd.put_hub_key(&self.c.data_dir());
        let target = self.sshd.target(Account::Key);
        let ssh = self.ssh();
        let pinned = self.c.rt.block_on(async {
            let probe = ssh.probe(&parse_target(&target).unwrap()).await.unwrap();
            ssh.pin(&probe).await.unwrap()
        });
        self.insert(id, &target, &pinned.alias, None);
    }

    fn insert(&self, id: &str, target: &str, alias: &str, remote_hub_id: Option<&str>) {
        let created_at = self
            .c
            .db()
            .query_row("SELECT COUNT(*) FROM machines", [], |r| r.get::<_, i64>(0));
        self.c
            .db()
            .execute(
                "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id,
                                       dedupe_key, os, created_at)
                 VALUES (?1, ?1, ?2, ?3, ?4, ?5, 'linux', ?6)",
                rusqlite::params![
                    id,
                    target,
                    alias,
                    remote_hub_id,
                    format!("pending-{id}"),
                    created_at.unwrap()
                ],
            )
            .unwrap();
    }

    fn view(&self, id: &str) -> MachineView {
        self.c
            .machines()
            .list()
            .into_iter()
            .find(|v| v.id == id)
            .unwrap_or_else(|| panic!("{id} is not on the list"))
    }

    /// Waits until the machine is `state`; offline counts once it has a reason (a machine
    /// that was never connected is offline without one).
    fn wait_state(&self, id: &str, state: MachineState, within: Duration) -> MachineView {
        let deadline = Instant::now() + within;
        loop {
            let view = self.view(id);
            if view.state == state && (state != MachineState::Offline || view.reason.is_some()) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "{id} is not {state:?} within {within:?}: {view:?}\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.c.data_dir().join("logs").join("core.log")).unwrap_or_default()
    }

    fn connect(&self, id: &str) {
        let machines = self.c.machines();
        self.c.rt.block_on(machines.connect(&id.to_string()));
    }

    fn disconnect(&self, id: &str, reason: Reason) {
        let machines = self.c.machines();
        self.c
            .rt
            .block_on(machines.disconnect(&id.to_string(), reason));
    }

    fn route(&self, id: &str) -> Route {
        self.c.machines().route(&id.to_string())
    }

    /// The local port of the machine's forward.
    fn local_port(&self, id: &str) -> u16 {
        match self.route(id) {
            Route::Up { base, .. } => base.rsplit(':').next().unwrap().parse().unwrap(),
            other => panic!("{id}: {other:?}"),
        }
    }

    /// Whether `keyuser` has a `cat` running: the forward's remote command waiting for its
    /// stdin.
    fn remote_cat(&self) -> bool {
        self.sshd
            .exec(Account::Key, "pgrep -u keyuser -x cat")
            .status
            .success()
    }

    fn logins(&self) -> usize {
        self.sshd.sshd_log().matches("Accepted publickey").count()
    }

    fn db_hub_id(&self, id: &str) -> (Option<String>, String) {
        self.c
            .db()
            .query_row(
                "SELECT remote_hub_id, dedupe_key FROM machines WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    fn sh(&self, script: &str) -> String {
        let out = self.sshd.exec(Account::Key, script);
        assert!(
            out.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

/// The `machine.state` events from the start of this run, read until `done` says so.
fn state_events(c: &TestCore, mut done: impl FnMut(&[Value]) -> bool) -> Vec<Value> {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut events = Vec::new();
    while !done(&events) {
        let event = next(&mut socket);
        if event["type"] == "machine.state" {
            events.push(event);
        }
    }
    events
}

fn states_of<'a>(events: &'a [Value], id: &str) -> Vec<&'a str> {
    events
        .iter()
        .filter(|e| e["data"]["id"] == id)
        .map(|e| e["data"]["state"].as_str().unwrap())
        .collect()
}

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
    assert_eq!(up.remote_api, Some(hub_core::API_VERSION));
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
    assert_eq!(resp.json()["api"], hub_core::API_VERSION);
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
    r.c.remote_start_wait = Some(Duration::from_secs(3));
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
    r.sh("~/.alweice-hub/bin/alweice-hub restart");
    let file = r.sh("cat ~/.alweice-hub/token").trim().to_string();
    assert_ne!(file, before);
    let machines = r.c.machines();
    assert!(r.c.rt.block_on(machines.refresh_token(&"m".to_string())));
    let Route::Up { token, .. } = r.route("m") else {
        panic!("not up");
    };
    assert_eq!(token, file);

    r.sh("rm ~/.alweice-hub/token");
    assert!(!r.c.rt.block_on(machines.refresh_token(&"m".to_string())));
    assert_eq!(r.view("m").state, MachineState::Connected);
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
