//! Updating a remote machine's hub (PRD-35): this core `A` and the remote `B` in this process
//! (`connect_to`), `B`'s update played by its fake `Updater`.

#![cfg(feature = "testing")]

mod common;

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use common::machines::{
    CONNECT_WITHIN, NO_RELEASE, OFFLINE_WITHIN, Rig, browser, connect_to, eventually, rig,
    with_token,
};
use common::{TestCore, live, next, req, sign_in, try_connect};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::release;
use hub_client::testing::signer::TestSigner;
use hub_machines::machines::{MachineState, Reason, Route};
use hub_machines::self_update::UpdateResult;
use hub_ssh::testing::{Account, Sshd};
use serde_json::{Value, json};

const WITHIN: Duration = Duration::from_secs(20);

/// `A` with machine `m1` connected to `B`, which reports version `0.0.2` once asked again.
fn pair() -> (TestCore, TestCore) {
    let a = common::start();
    let mut b = common::start();
    b.base_hooks_mut().version = Some("0.0.2".to_string());
    b.restart();
    // Answered once B has taken over the result of the core before it (none): a result the
    // test sets later would otherwise be taken for an update already running there.
    let bearer = b.bearer();
    let r = b.req(
        "GET",
        "/api/hub/update",
        &[("Authorization", &bearer)],
        None,
    );
    assert_eq!((r.status, r.json()), (200, Value::Null), "{}", r.body);
    connect_to(&a, "m1", &b);
    (a, b)
}

fn m1() -> String {
    "m1".to_string()
}

fn update(a: &TestCore) {
    let _runtime = a.rt.enter();
    a.machines().update(&m1()).unwrap();
}

#[test]
fn a_remote_update_says_running_then_the_state_then_its_result() {
    let (a, b) = pair();
    b.updater.set_results(vec![Some(UpdateResult::Running)]);
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    update(&a);
    eventually(WITHIN, "B was asked to update", || b.updater.starts() == 1);
    b.updater.set_results(vec![Some(UpdateResult::Done {
        from: Some("0.0.1".into()),
        to: "0.0.2".into(),
    })]);
    let mut events: Vec<Value> = Vec::new();
    while !events
        .iter()
        .any(|e| e["type"] == "machine.update" && e["data"]["status"] != "running")
    {
        let event = next(&mut socket);
        if event["type"] == "machine.update" || event["type"] == "machine.state" {
            events.push(event);
        }
    }
    let from_update: Vec<&Value> = events
        .iter()
        .skip_while(|e| e["type"] != "machine.update")
        .collect();
    let kinds: Vec<(&str, &str)> = from_update
        .iter()
        .map(|e| {
            (
                e["type"].as_str().unwrap(),
                e["data"]["id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("machine.update", "m1"),
            ("machine.state", "m1"),
            ("machine.update", "m1")
        ]
    );
    for e in &from_update {
        assert_eq!(e["machine"], "local");
    }
    assert_eq!(
        from_update[0]["data"],
        json!({"id": "m1", "status": "running"})
    );
    assert_eq!(from_update[1]["data"]["remoteVersion"], "0.0.2");
    assert_eq!(
        from_update[2]["data"],
        json!({"id": "m1", "status": "done", "from": "0.0.1", "to": "0.0.2"})
    );
    assert_eq!(
        a.machines().update_of(&m1()),
        Some(UpdateResult::Done {
            from: Some("0.0.1".into()),
            to: "0.0.2".into()
        })
    );
    assert!(!a.machines().is_updating(&m1()));
}

#[test]
fn the_state_said_again_after_an_update_keeps_the_relay_that_runs() {
    let (a, b) = pair();
    b.updater.set_results(vec![Some(UpdateResult::UpToDate {
        version: "0.0.2".into(),
    })]);
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    update(&a);
    eventually(WITHIN, "the update ended", || {
        a.machines().update_of(&m1()).is_some() && !a.machines().is_updating(&m1())
    });
    // Time for a relay started again to reach B and say `machine.resync` once more.
    std::thread::sleep(Duration::from_secs(2));
    let machines = a.machines();
    a.rt.block_on(machines.disconnect(&m1(), hub_machines::machines::Reason::Disconnected));
    let mut resyncs = 0;
    loop {
        let event = next(&mut socket);
        if event["type"] == "machine.resync" && event["data"]["id"] == "m1" {
            resyncs += 1;
        }
        if event["type"] == "machine.state" && event["data"]["state"] == "offline" {
            break;
        }
    }
    assert_eq!(resyncs, 1);
}

fn signed_in(c: &TestCore) -> String {
    c.set_password(live::PASSWORD);
    sign_in(c)
}

#[test]
fn a_remote_update_is_not_forwarded() {
    let (a, b) = pair();
    let cookie = signed_in(&a);
    let path = "/api/machines/m1/api/hub/update";
    for method in ["GET", "POST"] {
        let body = (method == "POST").then_some("{}");
        for r in [
            browser(&a, &cookie, method, path, body),
            with_token(&a, method, path, body),
        ] {
            assert_eq!(
                (r.status, r.code()),
                (404, "NOT_FORWARDED".to_string()),
                "{method}: {}",
                r.body
            );
        }
    }
    assert_eq!(b.updater.starts(), 0);
}

#[test]
fn reconnecting_removing_or_redeploying_waits_for_the_update() {
    let (a, b) = pair();
    b.updater.set_results(vec![Some(UpdateResult::Running)]);
    let cookie = signed_in(&a);
    update(&a);
    eventually(WITHIN, "B was asked to update", || b.updater.starts() == 1);
    let refused = [
        ("POST", "/api/machines/m1/connect"),
        ("DELETE", "/api/machines/m1"),
        ("POST", "/api/machines/m1/redeploy"),
    ];
    for (method, path) in refused {
        let r = browser(&a, &cookie, method, path, Some("{}"));
        assert_eq!(
            (r.status, r.code()),
            (409, "UPDATE_RUNNING".to_string()),
            "{method} {path}: {}",
            r.body
        );
        assert_eq!(
            r.json()["error"]["message"],
            "An update is already running. Wait for it to finish."
        );
    }
    let view = a.machines().get(&m1()).expect("still on the list");
    assert_eq!(view.state, MachineState::Connected);
    assert!(a.machines().is_updating(&m1()));
    // Renaming does not touch the remote.
    let r = browser(
        &a,
        &cookie,
        "PATCH",
        "/api/machines/m1",
        Some(r#"{"name":"x"}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(a.machines().get(&m1()).unwrap().name, "x");
}

#[test]
fn without_an_update_they_go_ahead() {
    let mut a = common::start();
    // The redeploy job runs on: an empty ssh config, and nothing to download from.
    let config = a.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    a.hooks_mut().ssh_config = Some(config);
    a.hooks_mut().install_base = Some(NO_RELEASE.to_string());
    a.restart();
    let b = common::start();
    for id in ["m1", "m2", "m3"] {
        connect_to(&a, id, &b);
    }
    let cookie = signed_in(&a);
    let r = browser(&a, &cookie, "POST", "/api/machines/m1/connect", Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    let r = browser(&a, &cookie, "DELETE", "/api/machines/m2", None);
    assert_eq!(r.status, 204, "{}", r.body);
    let r = browser(&a, &cookie, "POST", "/api/machines/m3/redeploy", Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert!(r.json()["job"].is_string());
}

/// The next `machine.update` or `machine.state` of `m1` on `socket` that `wanted` takes.
fn next_of_m1(socket: &mut common::Socket, kind: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    loop {
        let event = next(socket);
        if event["type"] == kind && event["data"]["id"] == "m1" && wanted(&event["data"]) {
            return event["data"].clone();
        }
    }
}

#[test]
fn an_update_still_running_when_connected_again_is_followed_to_its_end() {
    let (a, b) = pair();
    b.updater.set_results(vec![Some(UpdateResult::Running)]);
    update(&a);
    eventually(WITHIN, "B was asked to update", || b.updater.starts() == 1);
    let machines = a.machines();
    a.rt.block_on(machines.disconnect(&m1(), Reason::Disconnected));
    assert_eq!(a.machines().update_of(&m1()), None);
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    connect_to(&a, "m1", &b);
    let offline = |d: &Value| d["state"] == "offline";
    next_of_m1(&mut socket, "machine.state", offline);
    let running = next_of_m1(&mut socket, "machine.update", |_| true);
    assert_eq!(running, json!({"id": "m1", "status": "running"}));
    assert!(a.machines().is_updating(&m1()));
    let done = UpdateResult::Done {
        from: Some("0.0.1".into()),
        to: "0.0.2".into(),
    };
    b.updater.set_results(vec![Some(done.clone())]);
    let state = next_of_m1(&mut socket, "machine.state", |d| d["state"] == "connected");
    assert_eq!(state["remoteVersion"], "0.0.2");
    let ended = next_of_m1(&mut socket, "machine.update", |_| true);
    assert_eq!(ended["status"], "done");
    assert_eq!(a.machines().update_of(&m1()), Some(done));
}

#[test]
fn a_remote_core_started_over_as_another_version_is_read_again() {
    let (a, mut b) = pair();
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    // Said once the relay has B's first `hello`.
    next_of_m1(&mut socket, "machine.resync", |_| true);
    assert_eq!(
        a.machines().get(&m1()).unwrap().remote_version.as_deref(),
        Some("0.0.0-test")
    );
    // Another version with another token, on the same port: as an install by hand.
    b.base_hooks_mut().version = Some("0.0.3".to_string());
    b.token = "another-test-token-0123456789".to_string();
    a.machines().set_token_for_test(&m1(), &b.token);
    b.restart_on_same_port();
    let state = next_of_m1(&mut socket, "machine.state", |_| true);
    assert_eq!(
        (
            &state["state"],
            &state["remoteVersion"],
            &state["compatible"]
        ),
        (&json!("connected"), &json!("0.0.3"), &json!(true)),
        "{state}"
    );
    let view = a.machines().get(&m1()).unwrap();
    assert_eq!(view.remote_version.as_deref(), Some("0.0.3"));
    // Through the token read again.
    let resp = with_token(&a, "GET", "/api/machines/m1/api/hub", None);
    assert_eq!(resp.json()["version"], "0.0.3", "{}", resp.body);
}

// ---- a container machine (Linux only; `HUB_TEST_SSHD_IMAGE`) ----

/// The container's hub as version `0.0.1` (the test build reads its version from
/// `alweice-hub.test-version`; `update` compares `bin/VERSION`), its core stopped: the one
/// `install_hub` started has none of what the connection's `start` gives it.
fn old_remote(r: &Rig) {
    r.sh("~/.alweice-hub/bin/alweice-hub stop");
    r.sh(
        "cd ~/.alweice-hub/bin && printf 0.0.1 > alweice-hub.test-version \
         && printf '0.0.1\\n' > VERSION",
    );
}

/// The remote's `GET /api/hub/update` straight through the forward, with its token.
fn remote_update_state(r: &Rig, id: &str) -> Value {
    let Route::Up { base, host, token } = r.route(id) else {
        panic!("{id} is not up");
    };
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let bearer = format!("Bearer {token}");
    let resp = req(
        port,
        "GET",
        "/api/hub/update",
        &[("Host", &host), ("Authorization", &bearer)],
        None,
    );
    assert_eq!(resp.status, 200, "{}", resp.body);
    resp.json()
}

#[test]
fn connecting_puts_back_an_update_cut_off_in_the_middle_of_the_swap() {
    let Some(mut r) = rig(true) else {
        return;
    };
    old_remote(&r);
    // As `install` swaps: `VERSION`, the sidecar and the executable renamed to `.old` in that
    // order, the new executable and its version put in, the new `VERSION` not written yet;
    // the update that did it is gone.
    r.sh("cd ~/.alweice-hub/bin && mv VERSION VERSION.old \
         && mv alweice-hub.test-version alweice-hub.test-version.old \
         && mv alweice-hub alweice-hub.old && cp alweice-hub.old alweice-hub \
         && printf 0.0.2 > alweice-hub.test-version \
         && printf '{\"status\":\"running\",\"pid\":999999,\"startedAt\":1}' \
            > ../update-result.json");
    r.add_container("m1");
    r.c.restart();
    let view = r.wait_state("m1", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(view.remote_version.as_deref(), Some("0.0.1"));
    assert_eq!(r.sh("ls ~/.alweice-hub/bin | grep '\\.old$' || true"), "");
    assert_eq!(r.sh("cat ~/.alweice-hub/bin/VERSION").trim(), "0.0.1");
    // Not the file: the core that started took the result over and cleared it.
    assert_eq!(
        remote_update_state(&r, "m1"),
        json!({"status": "failed", "step": null,
               "message": "The update was interrupted; went back to 0.0.1.",
               "log": null, "kept": "0.0.1", "rollbackFailed": false})
    );
}

/// The container's Release name (the container is x86_64 Linux).
const ASSET: &str = "alweice-hub-x86_64-unknown-linux-musl";
/// A container update: the download, the swap, the new core starting (or the old one again).
const UPDATE_WITHIN: Duration = Duration::from_secs(180);

/// Machine `m1`, the container's hub at `0.0.1`, connected, and a Release server it updates
/// from, whose releases `signer` signs.
struct OldRemote {
    r: Rig,
    server: FakeRelease,
    signer: TestSigner,
}

impl OldRemote {
    /// `None` (said why) when the container tests cannot run here.
    fn start() -> Option<OldRemote> {
        let mut r = rig(true)?;
        let server = FakeRelease::start_on(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let signer = TestSigner::from_seed([1; 32]);
        let base = server.base_for(Sshd::host_gateway());
        old_remote(&r);
        r.sh(&format!(
            "cd ~/.alweice-hub/bin && printf '%s' '{base}/latest.json' > alweice-hub.test-latest-url \
             && printf '%s' '{}' > alweice-hub.test-update-key",
            signer.public_key_hex()
        ));
        // For the remote core, which the connection's `start` starts over SSH, and the update
        // it starts in turn.
        r.sshd
            .set_session_env(&[("HUB_TEST_RELEASE_BASE", base.as_str())]);
        r.add_container("m1");
        r.c.restart();
        r.wait_state("m1", MachineState::Connected, CONNECT_WITHIN);
        Some(OldRemote { r, server, signer })
    }

    /// Publishes `version` of the container's executable, signed by `signer`, as the latest.
    fn publish_by(&self, signer: &TestSigner, version: &str, extra: &[(&str, &[u8])]) {
        let exe = std::fs::read(Sshd::linux_exe().unwrap()).unwrap();
        release::publish(&self.server, signer, version, ASSET, &exe, true, extra);
    }

    fn publish(&self, version: &str, extra: &[(&str, &[u8])]) {
        self.publish_by(&self.signer, version, extra);
    }

    /// Updates `m1` and waits for the result; with it, the `machine.state` and `machine.update`
    /// events of `m1` from when it was asked (the `running` one first).
    fn update(&self) -> (Value, Vec<Value>) {
        let c = &self.r.c;
        {
            let _runtime = c.rt.enter();
            c.machines().update(&m1()).unwrap();
        }
        let deadline = Instant::now() + UPDATE_WITHIN;
        while c.machines().is_updating(&m1()) {
            assert!(
                Instant::now() < deadline,
                "no result within {UPDATE_WITHIN:?}\n{}",
                self.remote_log()
            );
            std::thread::sleep(Duration::from_millis(500));
        }
        let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
        assert_eq!(next(&mut socket)["type"], "hello");
        let mut events: Vec<Value> = Vec::new();
        loop {
            let event = next(&mut socket);
            let kind = event["type"].as_str().unwrap_or_default();
            if event["data"]["id"] != "m1" {
                continue;
            }
            if kind == "machine.update" && event["data"]["status"] == "running" {
                events.clear();
            }
            if kind == "machine.update" || kind == "machine.state" {
                events.push(event.clone());
            }
            if kind == "machine.update" && event["data"]["status"] != "running" {
                let mut result = event["data"].clone();
                result.as_object_mut().unwrap().remove("id");
                return (result, events);
            }
        }
    }

    /// The remote hub's own log, for a failure's message.
    fn remote_log(&self) -> String {
        let out = self
            .r
            .sshd
            .exec(Account::Key, "cat ~/.alweice-hub/logs/core.log");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

fn is_remote_core_log(log: &Value) -> bool {
    log.as_str()
        .is_some_and(|l| l.ends_with("/.alweice-hub/logs/core.log"))
}

#[test]
fn a_container_machine_updates_to_the_next_version() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    let r = &o.r;
    o.publish("0.0.2", &[]);
    let warnings = r.view("m1").warnings;
    let config = r.sh("~/.alweice-hub/bin/alweice-hub config list");
    let (result, events) = o.update();
    assert_eq!(
        result,
        json!({"status": "done", "from": "0.0.1", "to": "0.0.2"}),
        "{}",
        o.remote_log()
    );
    let new_state = events
        .iter()
        .position(|e| e["type"] == "machine.state" && e["data"]["remoteVersion"] == "0.0.2")
        .expect("a machine.state with the new version");
    assert!(new_state < events.len() - 1, "{events:#?}");
    let view = r.view("m1");
    assert_eq!(
        (view.state, view.compatible, view.warnings),
        (MachineState::Connected, true, warnings)
    );
    assert_eq!(r.sh("~/.alweice-hub/bin/alweice-hub config list"), config);
    assert_eq!(
        r.sh("test -e ~/.alweice-hub/bin/alweice-web && echo there || true"),
        ""
    );
    // Through the same forward, without connecting again.
    let resp = with_token(&r.c, "GET", "/api/machines/m1/api/hub", None);
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert_eq!(resp.json()["version"], "0.0.2");
}

#[test]
fn a_failed_download_keeps_the_old_version() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    o.publish("0.0.2", &[]);
    o.server.not_found("0.0.2", ASSET);
    let (result, _) = o.update();
    // Nothing was swapped: `kept` is null (PRD35-S1 V7), the old version stays.
    assert_eq!(
        (&result["status"], &result["step"], &result["kept"]),
        (&json!("failed"), &json!("download"), &Value::Null),
        "{result}"
    );
    assert!(is_remote_core_log(&result["log"]), "{result}");
    let view = o.r.view("m1");
    assert_eq!(
        (view.state, view.remote_version.as_deref()),
        (MachineState::Connected, Some("0.0.1"))
    );
}

#[test]
fn a_release_signed_by_another_key_is_not_installed() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    o.publish_by(&TestSigner::from_seed([2; 32]), "0.0.2", &[]);
    let (result, _) = o.update();
    assert_eq!(
        (&result["status"], &result["step"]),
        (&json!("failed"), &json!("verify")),
        "{result}"
    );
    let view = o.r.view("m1");
    assert_eq!(
        (view.state, view.remote_version.as_deref()),
        (MachineState::Connected, Some("0.0.1"))
    );
    let resp = with_token(&o.r.c, "GET", "/api/machines/m1/api/hub", None);
    assert_eq!(resp.status, 200, "{}", resp.body);
}

#[test]
fn a_new_version_that_does_not_start_goes_back_to_the_old_one() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    let fail_serve = format!("{ASSET}.test-fail-serve");
    o.publish("0.0.2", &[(&fail_serve, b"")]);
    let (result, _) = o.update();
    assert_eq!(
        (
            &result["status"],
            &result["kept"],
            &result["rollbackFailed"]
        ),
        (&json!("failed"), &json!("0.0.1"), &json!(false)),
        "{result}"
    );
    assert!(
        result["message"].as_str().unwrap().contains("Kept 0.0.1."),
        "{result}"
    );
    let view = o.r.view("m1");
    assert_eq!(
        (view.state, view.remote_version.as_deref()),
        (MachineState::Connected, Some("0.0.1"))
    );
}

#[test]
fn a_remote_that_cannot_go_back_either_is_read_from_its_result_file() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    let fail_serve = format!("{ASSET}.test-fail-serve");
    o.publish("0.0.2", &[(&fail_serve, b"")]);
    // The old version fails too once it is started again (the one running now already has).
    o.r.sh("touch ~/.alweice-hub/bin/alweice-hub.test-fail-serve");
    let (result, events) = o.update();
    assert_eq!(
        (&result["status"], &result["rollbackFailed"]),
        (&json!("failed"), &json!(true)),
        "{result}"
    );
    assert_eq!(
        result["message"].as_str().unwrap().lines().last(),
        Some("Could not go back to 0.0.1; run the install command again to repair."),
        "{result}"
    );
    let last_two: Vec<(&Value, &Value, &Value)> = events[events.len() - 2..]
        .iter()
        .map(|e| (&e["type"], &e["data"]["state"], &e["data"]["reason"]))
        .collect();
    assert_eq!(
        last_two,
        [
            (
                &json!("machine.state"),
                &json!("offline"),
                &json!("start_failed")
            ),
            (&json!("machine.update"), &Value::Null, &Value::Null),
        ],
        "{events:#?}"
    );
}

#[test]
fn a_remote_on_the_latest_version_stays_as_it_is() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    o.publish("0.0.1", &[]);
    let pid = o.r.sshd.hub_status(Account::Key)["pid"].clone();
    let (result, _) = o.update();
    assert_eq!(
        result,
        json!({"status": "up_to_date", "version": "0.0.1"}),
        "{}",
        o.remote_log()
    );
    assert_eq!(o.r.sshd.hub_status(Account::Key)["pid"], pid);
}

#[test]
fn a_remote_install_under_way_refuses_the_update() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    o.publish("0.0.2", &[]);
    // Another install holds the lock: `flock` as `install` takes it.
    o.r.sh("setsid nohup flock ~/.alweice-hub/install.lock -c 'sleep 120' >/dev/null 2>&1 &");
    eventually(WITHIN, "the install lock is held", || {
        o.r.sshd
            .exec(Account::Key, "flock -n ~/.alweice-hub/install.lock true")
            .status
            .code()
            == Some(1)
    });
    let (result, _) = o.update();
    assert_eq!(
        result,
        json!({"status": "failed", "step": null,
               "message": "Another install or uninstall is running. Try again when it finishes.",
               "log": null, "kept": null, "rollbackFailed": false})
    );
}

#[test]
fn losing_the_machine_while_it_updates_gives_its_result_once_connected_again() {
    let Some(o) = OldRemote::start() else {
        return;
    };
    let r = &o.r;
    o.publish("0.0.2", &[]);
    {
        let _runtime = r.c.rt.enter();
        r.c.machines().update(&m1()).unwrap();
    }
    // The remote update has started (it wrote its result file) before the network goes.
    eventually(WITHIN, "the remote update started", || {
        r.sshd
            .exec(Account::Key, "test -f ~/.alweice-hub/update-result.json")
            .status
            .success()
    });
    r.sshd.disconnect_network();
    r.wait_state("m1", MachineState::Offline, OFFLINE_WITHIN);
    assert_eq!(r.c.machines().update_of(&m1()), None);
    r.sshd.reconnect_network();
    // The update ends on the remote by itself, done or put back.
    eventually(UPDATE_WITHIN, "the remote update ended", || {
        let out = r.sshd.exec(
            Account::Key,
            "cat ~/.alweice-hub/update-result.json 2>/dev/null || true",
        );
        !String::from_utf8_lossy(&out.stdout).contains("\"running\"")
    });
    r.connect("m1");
    r.wait_state("m1", MachineState::Connected, CONNECT_WITHIN);
    // Connected again, the remote core says how the update stands: one still running is
    // followed again until its result.
    let deadline = Instant::now() + UPDATE_WITHIN;
    let result = loop {
        match r.c.machines().update_of(&m1()) {
            Some(UpdateResult::Running) | None => {}
            Some(result) => break result,
        }
        assert!(
            Instant::now() < deadline,
            "no result within {UPDATE_WITHIN:?}\n{}",
            o.remote_log()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    let status = r.sshd.hub_status(Account::Key);
    let view = r.view("m1");
    assert_eq!(
        view.remote_version.as_deref(),
        status["version"].as_str(),
        "{status}"
    );
    match &result {
        UpdateResult::Done { to, .. } => assert_eq!(Some(to.as_str()), status["version"].as_str()),
        // The network gone, the download may fail too (no `kept` then): the old version stays.
        UpdateResult::Failed { kept, .. } => {
            assert_eq!(status["version"], "0.0.1", "{result:?}");
            if let Some(kept) = kept {
                assert_eq!(kept, "0.0.1", "{result:?}");
            }
        }
        other => panic!("not a result: {other:?}"),
    }
    // No result went out while the machine was lost: only `running` until it was connected
    // again.
    let mut socket = try_connect(&r.c, "since=0", &[("Authorization", &r.c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut updates = Vec::new();
    let mut went_offline = false;
    loop {
        let event = next(&mut socket);
        let state = &event["data"]["state"];
        if event["type"] == "machine.update" {
            updates.push(event["data"]["status"].clone());
            if event["data"]["status"] != "running" {
                break;
            }
        } else if event["type"] == "machine.state" && !updates.is_empty() {
            went_offline |= state == "offline";
            if went_offline && state == "connected" && !updates.contains(&json!("connected")) {
                updates.push(json!("connected"));
            }
        }
    }
    let ended = updates.pop().unwrap();
    assert_ne!(ended, json!("running"));
    assert!(
        updates == [json!("running"), json!("connected")]
            || updates == [json!("running"), json!("connected"), json!("running")],
        "{updates:?}"
    );
}
