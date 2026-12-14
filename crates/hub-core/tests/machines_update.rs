//! Updating a remote machine's hub (PRD-35): this core `A` and the remote `B` in this process
//! (`connect_to`), `B`'s update played by its fake `Updater`.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::machines::{
    CONNECT_WITHIN, NO_RELEASE, Rig, browser, connect_to, eventually, rig, with_token,
};
use common::{TestCore, live, next, req, sign_in, try_connect};
use hub_core::machines::{MachineState, Route};
use hub_core::self_update::UpdateResult;
use serde_json::{Value, json};

const WITHIN: Duration = Duration::from_secs(20);

/// `A` with machine `m1` connected to `B`, which reports version `0.0.2` once asked again.
fn pair() -> (TestCore, TestCore) {
    let a = TestCore::start(&[]);
    let mut b = TestCore::start(&[]);
    b.version = Some("0.0.2".to_string());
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
    a.rt.block_on(machines.disconnect(&m1(), hub_core::machines::Reason::Disconnected));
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
    let mut a = TestCore::start(&[]);
    // The redeploy job runs on: an empty ssh config, and nothing to download from.
    let config = a.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    a.ssh_config = Some(config);
    a.install_base = Some(NO_RELEASE.to_string());
    a.restart();
    let b = TestCore::start(&[]);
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
