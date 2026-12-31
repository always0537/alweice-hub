#![cfg(feature = "testing")]

mod common;

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::machines::{
    CONNECT_WITHIN, OFFLINE_WITHIN, Rig, browser, connect_to, eventually, rig, with_token,
};
use common::{TestCore, live, next, req, sign_in, try_connect};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::release;
use hub_client::testing::signer::TestSigner;
use hub_machines::machines::{MachineState, Route};
use hub_machines::self_update::UpdateResult;
use hub_machines::testing::FakeSessions;
use hub_machines::testing::sessions::working;
use hub_ssh::testing::{Account, Sshd};
use serde_json::{Value, json};

const WITHIN: Duration = Duration::from_secs(20);

fn pair() -> (TestCore, TestCore) {
    let a = common::start();
    let mut b = common::start();
    b.base_hooks_mut().version = Some("0.0.2".to_string());
    b.restart();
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
    assert_eq!(b.updater.prepares(), 0);
}

#[test]
fn reconnecting_removing_or_redeploying_waits_for_the_update() {
    let (a, b) = pair();
    b.updater.set_results(vec![Some(UpdateResult::INSTALLING)]);
    let cookie = signed_in(&a);
    update(&a);
    eventually(WITHIN, "B installs", || a.machines().is_updating(&m1()));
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

fn next_of_m1(socket: &mut common::Socket, kind: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    loop {
        let event = next(socket);
        if event["type"] == kind && event["data"]["id"] == "m1" && wanted(&event["data"]) {
            return event["data"].clone();
        }
    }
}

#[test]
fn a_remote_waits_for_its_agents() {
    let (a, b) = pair();
    let agents: Arc<FakeSessions> = Arc::default();
    agents.set_working(&["01A", "01B"]);
    b.state().set_sessions_for_update(agents.clone());
    b.updater
        .set_ready("0.0.2", vec![Some(UpdateResult::INSTALLING)]);
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let wait = |ids: &[&str]| {
        let sessions: Vec<_> = ids.iter().map(|id| working(id)).collect();
        json!({"id": "m1", "status": "waiting", "to": "0.0.2", "for": null, "sessions": sessions})
    };
    let mut next_update = || next_of_m1(&mut socket, "machine.update", |_| true);

    update(&a);
    let preparing = json!({"id": "m1", "status": "running", "phase": "preparing"});
    assert_eq!(next_update(), preparing);
    assert_eq!(next_update(), wait(&["01A", "01B"]));
    agents.stops("01A");
    assert_eq!(next_update(), wait(&["01B"]));
    assert!(!a.machines().is_updating(&m1()));
    agents.stops("01B");
    let installing = json!({"id": "m1", "status": "running", "phase": "installing"});
    assert_eq!(next_update(), installing);
    let done = UpdateResult::Done {
        from: Some("0.0.1".into()),
        to: "0.0.2".into(),
    };
    b.updater.set_results(vec![Some(done.clone())]);
    assert_eq!(next_update()["status"], "done");
    assert_eq!(a.machines().update_of(&m1()), Some(done));
    let view = a.machines().get(&m1()).unwrap();
    assert_eq!(view.remote_version.as_deref(), Some("0.0.2"));
}

#[test]
fn a_remote_core_started_over_as_another_version_is_read_again() {
    let (a, mut b) = pair();
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    next_of_m1(&mut socket, "machine.resync", |_| true);
    assert_eq!(
        a.machines().get(&m1()).unwrap().remote_version.as_deref(),
        Some("0.0.0-test")
    );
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
    let resp = with_token(&a, "GET", "/api/machines/m1/api/hub", None);
    assert_eq!(resp.json()["version"], "0.0.3", "{}", resp.body);
}

fn old_remote(r: &Rig) {
    r.sh("~/.alweice-hub/bin/alweice-hub stop");
    r.sh(
        "cd ~/.alweice-hub/bin && printf 0.0.1 > alweice-hub.test-version \
         && printf '0.0.1\\n' > VERSION",
    );
}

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
    assert_eq!(
        remote_update_state(&r, "m1"),
        json!({"status": "failed", "step": null,
               "message": "The update was interrupted; went back to 0.0.1.",
               "log": null, "kept": "0.0.1", "rollbackFailed": false})
    );
}

const ASSET: &str = "alweice-hub-x86_64-unknown-linux-musl";
const UPDATE_WITHIN: Duration = Duration::from_secs(180);

struct OldRemote {
    r: Rig,
    server: FakeRelease,
    signer: TestSigner,
}

impl OldRemote {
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
        r.sshd
            .set_session_env(&[("HUB_TEST_RELEASE_BASE", base.as_str())]);
        r.add_container("m1");
        r.c.restart();
        r.wait_state("m1", MachineState::Connected, CONNECT_WITHIN);
        Some(OldRemote { r, server, signer })
    }

    fn publish_by(&self, signer: &TestSigner, version: &str, extra: &[(&str, &[u8])]) {
        let exe = std::fs::read(Sshd::linux_exe().unwrap()).unwrap();
        release::publish(&self.server, signer, version, ASSET, &exe, true, extra);
    }

    fn publish(&self, version: &str, extra: &[(&str, &[u8])]) {
        self.publish_by(&self.signer, version, extra);
    }

    fn update(&self) -> (Value, Vec<Value>) {
        let c = &self.r.c;
        {
            let _runtime = c.rt.enter();
            c.machines().update(&m1()).unwrap();
        }
        let deadline = Instant::now() + UPDATE_WITHIN;
        while c.machines().is_followed(&m1()) {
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

    fn remote_log(&self) -> String {
        let out = self
            .r
            .sshd
            .exec(Account::Key, "cat ~/.alweice-hub/logs/core.log");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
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
    let resp = with_token(&r.c, "GET", "/api/machines/m1/api/hub", None);
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert_eq!(resp.json()["version"], "0.0.2");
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
    eventually(UPDATE_WITHIN, "the remote update ended", || {
        let out = r.sshd.exec(
            Account::Key,
            "cat ~/.alweice-hub/update-result.json 2>/dev/null || true",
        );
        !String::from_utf8_lossy(&out.stdout).contains("\"running\"")
    });
    eventually(UPDATE_WITHIN, "the machine is connected again", || {
        r.connect("m1");
        r.view("m1").state == MachineState::Connected
    });
    let deadline = Instant::now() + UPDATE_WITHIN;
    let result = loop {
        match r.c.machines().update_of(&m1()) {
            Some(result) if !result.is_followed() => break result,
            _ => {}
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
        UpdateResult::Failed { kept, .. } => {
            assert_eq!(status["version"], "0.0.1", "{result:?}");
            if let Some(kept) = kept {
                assert_eq!(kept, "0.0.1", "{result:?}");
            }
        }
        other => panic!("not a result: {other:?}"),
    }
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
    updates.dedup();
    assert!(
        updates == [json!("running"), json!("connected")]
            || updates == [json!("running"), json!("connected"), json!("running")],
        "{updates:?}"
    );
}
