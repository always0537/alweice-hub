//! Updating hubs from the browser (PRD-35 C4): `GET /api/machines`' versions and updates,
//! `POST /api/update`, and an update batch carried on after this hub restarts. This core `A`
//! updates itself through its fake `Updater`; its machines `m1`, `m2` are other cores in this
//! process (`connect_to`), each updated through its own fake `Updater`.

#![cfg(feature = "testing")]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::machines::{browser, connect_to, eventually, free_port, with_token};
use common::{Resp, TestCore, live, next, sign_in, try_connect};
use hub_machines::machines::MachineState;
use hub_machines::self_update::{StartFailure, UpdateResult};
use serde_json::{Value, json};
use tokio::sync::Notify;

const WITHIN: Duration = Duration::from_secs(20);

/// A core that has taken over the result of the core before it (none): a result the test sets
/// later would otherwise be taken for one left behind.
fn core() -> TestCore {
    let c = common::start();
    taken_over(&c);
    c
}

fn taken_over(c: &TestCore) {
    let r = with_token(c, "GET", "/api/hub/update", None);
    assert_eq!(r.status, 200, "{}", r.body);
}

fn machines(c: &TestCore) -> Value {
    let r = with_token(c, "GET", "/api/machines", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn machine<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not on the list: {list}"))
}

/// The version `GET /api/hub` reports.
fn version(c: &TestCore) -> String {
    let r = with_token(c, "GET", "/api/hub", None);
    r.json()["version"].as_str().unwrap().to_string()
}

#[test]
fn the_list_holds_each_version_against_latest_and_this_hub() {
    let a = core();
    let b = core();
    a.updater.set_latest(Some("9.9.9"));
    connect_to(&a, "m1", &b);
    let list = machines(&a);
    assert_eq!(list["local"]["hasUpdate"], true);
    let m1 = machine(&list, "m1");
    assert_eq!(m1["hasUpdate"], true, "{m1}");
    assert_eq!(m1["newerThanLocal"], false, "{m1}");
}

#[test]
fn the_list_shows_latest_this_hub_each_update_and_the_batch() {
    let a = core();
    let b = core();
    let mut socket = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    connect_to(&a, "m1", &b);

    let list = machines(&a);
    assert_eq!(list["latest"], Value::Null);
    assert_eq!(
        list["local"],
        json!({"version": version(&a), "api": hub_base::API_VERSION, "update": null, "hasUpdate": false})
    );
    assert_eq!(list["batch"], Value::Null);
    assert!(list["configHosts"].is_array(), "{list}");
    let m1 = machine(&list, "m1");
    let mut keys: Vec<&str> = m1.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "actions",
            "compatible",
            "features",
            "hasUpdate",
            "id",
            "name",
            "newerThanLocal",
            "os",
            "reason",
            "remoteApi",
            "remoteVersion",
            "state",
            "target",
            "update",
            "warnings"
        ]
    );
    assert_eq!(m1["update"], Value::Null);

    a.updater.set_latest(Some("9.9.9"));
    assert_eq!(machines(&a)["latest"], "9.9.9");

    let event = loop {
        let event = next(&mut socket);
        if event["type"] == "machine.state" && event["data"]["id"] == "m1" {
            break event;
        }
    };
    for key in ["update", "hasUpdate", "newerThanLocal"] {
        assert!(event["data"].get(key).is_none(), "{key}: {event}");
    }
}

fn signed_in(c: &TestCore) -> String {
    c.set_password(live::PASSWORD);
    sign_in(c)
}

/// `POST /api/update` as the signed-in browser.
fn post(c: &TestCore, cookie: &str, body: &str) -> Resp {
    browser(c, cookie, "POST", "/api/update", Some(body))
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(
        (r.status, r.code()),
        (status, code.to_string()),
        "{}",
        r.body
    );
}

fn plan_file(c: &TestCore) -> PathBuf {
    c.data_dir().join("update-plan.json")
}

/// `B`, whose update runs until the test says otherwise.
fn remote() -> TestCore {
    let b = core();
    b.updater.set_results(vec![Some(UpdateResult::Running)]);
    b
}

/// `A` signed in, with `m1` connected to `B` and `m2` to `B2`.
struct Hubs {
    a: TestCore,
    b: TestCore,
    b2: TestCore,
    cookie: String,
}

fn hubs() -> Hubs {
    let a = core();
    let (b, b2) = (remote(), remote());
    connect_to(&a, "m1", &b);
    connect_to(&a, "m2", &b2);
    let cookie = signed_in(&a);
    Hubs { a, b, b2, cookie }
}

/// Puts machine `id`, whose target nobody listens on, in `c`'s database. Takes effect on
/// `restart()`.
fn add_row(c: &TestCore, id: &str) {
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key,
                                   os, created_at)
             VALUES (?1, ?1, ?2, ?3, NULL, ?4, 'linux', 0)",
            rusqlite::params![
                id,
                format!("user@127.0.0.1:{}", free_port()),
                format!("alweice-{id}"),
                format!("pending-{id}")
            ],
        )
        .unwrap();
}

/// `c` with no ssh config of the user's: its machines are tried with nothing but their target.
fn own_ssh_config(c: &mut TestCore) {
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.hooks_mut().ssh_config = Some(config);
}

/// [`add_row`], then `c` restarted until the machine is offline as unreachable.
fn add_offline(c: &mut TestCore, id: &str) {
    add_row(c, id);
    own_ssh_config(c);
    c.restart();
    taken_over(c);
    wait_settled(c, id);
}

/// Waits until the connection the core tried on its start has ended: `id` is connected, or
/// offline with a reason.
fn wait_settled(c: &TestCore, id: &str) {
    eventually(Duration::from_secs(30), "the machine settled", || {
        c.machines()
            .get(&id.to_string())
            .is_some_and(|m| match m.state {
                MachineState::Connected => true,
                MachineState::Offline => m.reason.is_some(),
                MachineState::Connecting => false,
            })
    });
}

#[test]
fn the_token_cannot_update() {
    let h = hubs();
    let r = with_token(
        &h.a,
        "POST",
        "/api/update",
        Some(r#"{"local":true,"machines":[]}"#),
    );
    assert_error(&r, 403, "BROWSER_ONLY");
    assert_eq!(h.a.updater.starts(), 0);
    assert!(!plan_file(&h.a).exists());
}

#[test]
fn only_a_signed_in_browser_has_the_hub_check_for_a_release() {
    let a = core();
    a.updater.release("9.9.9");
    let r = with_token(&a, "POST", "/api/update/check", Some("{}"));
    assert_error(&r, 403, "BROWSER_ONLY");
    assert_eq!(a.updater.checks(), 0);

    let cookie = signed_in(&a);
    let r = browser(&a, &cookie, "POST", "/api/update/check", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(a.updater.checks(), 1);
    assert_eq!(machines(&a)["latest"], "9.9.9");
}

#[test]
fn a_locked_browser_cannot_update() {
    let h = hubs();
    let r = browser(&h.a, &h.cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let r = post(&h.a, &h.cookie, r#"{"local":true,"machines":["m1"]}"#);
    assert_error(&r, 423, "LOCKED");
    assert_eq!(h.a.updater.starts(), 0);
    assert_eq!(h.b.updater.starts(), 0);
    assert!(!plan_file(&h.a).exists());
}

#[test]
fn a_request_without_anything_to_update_or_of_the_wrong_shape_is_refused() {
    let h = hubs();
    for body in [r#"{"local":false,"machines":[]}"#, "{}"] {
        assert_error(&post(&h.a, &h.cookie, body), 400, "NOTHING_TO_UPDATE");
    }
    for body in [
        r#"{"local":"yes"}"#,
        r#"{"machines":"m1"}"#,
        r#"{"machines":[1]}"#,
        r#"["m1"]"#,
    ] {
        assert_error(&post(&h.a, &h.cookie, body), 400, "BAD_REQUEST");
    }
    assert_eq!(h.a.updater.starts(), 0);
    assert_eq!(h.b.updater.starts(), 0);
}

#[test]
fn every_machine_must_be_on_the_list_and_connected() {
    let mut a = common::start();
    add_offline(&mut a, "gone");
    let b = remote();
    connect_to(&a, "m1", &b);
    let cookie = signed_in(&a);
    assert_error(
        &post(&a, &cookie, r#"{"machines":["m1","nope"]}"#),
        404,
        "MACHINE_NOT_FOUND",
    );
    let r = post(&a, &cookie, r#"{"machines":["m1","gone"]}"#);
    assert_error(&r, 503, "MACHINE_OFFLINE");
    assert_eq!(
        r.json()["error"]["message"],
        "This machine is offline. Reconnect it first."
    );
    // Long enough for an update started anyway to have reached B.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(b.updater.starts(), 0);
    assert_eq!(a.updater.starts(), 0);
    assert_eq!(machines(&a)["batch"], Value::Null);
}

#[test]
fn remote_machines_update_together() {
    let h = hubs();
    let r = post(&h.a, &h.cookie, r#"{"local":false,"machines":["m1","m2"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"local": false, "machines": ["m1", "m2"]}));
    // Both have started while neither has ended.
    eventually(WITHIN, "B and B2 were asked to update", || {
        h.b.updater.starts() == 1 && h.b2.updater.starts() == 1
    });
    assert_eq!(h.a.updater.starts(), 0);
    assert!(!plan_file(&h.a).exists());
    let list = machines(&h.a);
    let batch = &list["batch"];
    assert!(
        ulid::Ulid::from_string(batch["id"].as_str().unwrap()).is_ok(),
        "{batch}"
    );
    assert_eq!(batch["local"], false);
    assert_eq!(batch["machines"], json!(["m1", "m2"]));
    assert_eq!(batch["started"], true);
    assert_eq!(machine(&list, "m1")["update"], json!({"status": "running"}));
}

#[test]
fn another_machine_may_update_meanwhile_but_not_the_same_one() {
    let h = hubs();
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    eventually(WITHIN, "B was asked to update", || {
        h.b.updater.starts() == 1
    });
    let r = post(&h.a, &h.cookie, r#"{"machines":["m2"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    let r = post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    assert_eq!(
        r.json()["error"]["message"],
        "An update is already running. Wait for it to finish."
    );
    eventually(WITHIN, "B2 was asked to update", || {
        h.b2.updater.starts() == 1
    });
    assert_eq!(h.b.updater.starts(), 1);
}

fn plan(c: &TestCore) -> Option<Value> {
    let text = std::fs::read_to_string(plan_file(c)).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

fn batch_id(c: &TestCore) -> String {
    machines(c)["batch"]["id"].as_str().unwrap().to_string()
}

/// `A`'s update runs until the test says otherwise, and its latest version is newer than its
/// own: it is behind.
fn behind(h: &Hubs) {
    h.a.updater.set_results(vec![Some(UpdateResult::Running)]);
    h.a.updater.set_latest(Some("9.9.9"));
}

fn up_to_date() -> UpdateResult {
    UpdateResult::UpToDate {
        version: "9.9.9".into(),
    }
}

fn failed() -> UpdateResult {
    UpdateResult::Failed {
        step: Some("verify".into()),
        message: "The new version did not start.".into(),
        log: Some("update.log".into()),
        kept: Some("0.7.0".into()),
        rollback_failed: false,
    }
}

/// Long enough for an update started anyway to have reached its machine.
fn settle() {
    std::thread::sleep(Duration::from_secs(2));
}

#[test]
fn a_hub_behind_updates_itself_first() {
    let h = hubs();
    behind(&h);
    let r = post(&h.a, &h.cookie, r#"{"local":false,"machines":["m1"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"local": true, "machines": ["m1"]}));
    assert_eq!(h.a.updater.starts(), 1);
    let list = machines(&h.a);
    assert_eq!(list["batch"]["local"], true);
    assert_eq!(list["batch"]["machines"], json!(["m1"]));
    assert_eq!(list["batch"]["started"], false);
    assert_eq!(
        plan(&h.a),
        Some(json!({"batch": list["batch"]["id"], "machines": ["m1"]}))
    );
    settle();
    assert_eq!(h.b.updater.starts(), 0);
}

#[test]
fn this_hub_alone_updates_whatever_latest_says() {
    let h = hubs();
    h.a.updater.set_results(vec![Some(UpdateResult::Running)]);
    let r = post(&h.a, &h.cookie, r#"{"local":true,"machines":[]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"local": true, "machines": []}));
    assert_eq!(h.a.updater.starts(), 1);
    assert_eq!(
        plan(&h.a),
        Some(json!({"batch": batch_id(&h.a), "machines": []}))
    );
}

#[test]
fn up_to_date_here_goes_on_with_the_remote_machines() {
    let h = hubs();
    behind(&h);
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    h.a.updater.set_results(vec![Some(up_to_date())]);
    eventually(WITHIN, "B was asked to update", || {
        h.b.updater.starts() == 1
    });
    assert!(!plan_file(&h.a).exists());
    let list = machines(&h.a);
    assert_eq!(list["local"]["update"], json!(up_to_date()));
    assert_eq!(list["batch"]["started"], true);
    assert_eq!(machine(&list, "m1")["update"], json!({"status": "running"}));
}

#[test]
fn a_failed_update_here_leaves_the_remote_machines_alone() {
    let h = hubs();
    behind(&h);
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    h.a.updater.set_results(vec![Some(failed())]);
    eventually(WITHIN, "the update here failed", || {
        machines(&h.a)["local"]["update"] == json!(failed())
    });
    eventually(WITHIN, "the plan is gone", || !plan_file(&h.a).exists());
    settle();
    assert_eq!(h.b.updater.starts(), 0);
    assert_eq!(machine(&machines(&h.a), "m1")["update"], Value::Null);
}

#[test]
fn an_update_here_that_cannot_start_keeps_the_batch_before() {
    let h = hubs();
    h.b.updater.set_results(vec![Some(up_to_date())]);
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    let before = machines(&h.a)["batch"].clone();
    eventually(WITHIN, "the batch before is done", || {
        machine(&machines(&h.a), "m1")["update"] == json!(up_to_date())
    });
    let busy = "Another install or uninstall is running. Try again when it finishes.";
    h.a.updater
        .set_start(Some(StartFailure::Busy(busy.to_string())));
    let r = post(&h.a, &h.cookie, r#"{"local":true}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    assert_eq!(r.json()["error"]["message"], busy);
    assert!(!plan_file(&h.a).exists());
    h.a.updater
        .set_start(Some(StartFailure::Other("boom".to_string())));
    let r = post(&h.a, &h.cookie, r#"{"local":true}"#);
    assert_error(&r, 424, "UPDATE_START_FAILED");
    assert_eq!(r.json()["error"]["message"], "boom");
    assert!(!plan_file(&h.a).exists());
    assert_eq!(machines(&h.a)["batch"], before);
}

#[test]
fn an_update_here_that_cannot_start_leaves_no_batch() {
    let h = hubs();
    h.a.updater
        .set_start(Some(StartFailure::Other("boom".to_string())));
    let r = post(&h.a, &h.cookie, r#"{"local":true}"#);
    assert_error(&r, 424, "UPDATE_START_FAILED");
    assert!(!plan_file(&h.a).exists());
    assert_eq!(machines(&h.a)["batch"], Value::Null);
}

#[test]
fn nothing_else_while_this_hub_updates() {
    let h = hubs();
    h.a.updater.set_results(vec![Some(UpdateResult::Running)]);
    assert_eq!(post(&h.a, &h.cookie, r#"{"local":true}"#).status, 202);
    let r = post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    settle();
    assert_eq!(h.b.updater.starts(), 0);
}

#[test]
fn this_hub_waits_for_the_remote_updates() {
    let h = hubs();
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    eventually(WITHIN, "B was asked to update", || {
        h.b.updater.starts() == 1
    });
    let r = post(&h.a, &h.cookie, r#"{"local":true,"machines":[]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    // Behind, so `m2` would need this hub updated first.
    h.a.updater.set_latest(Some("9.9.9"));
    let r = post(&h.a, &h.cookie, r#"{"machines":["m2"]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    assert_eq!(h.a.updater.starts(), 0);
    assert_eq!(h.b2.updater.starts(), 0);
}

#[test]
fn this_hubs_update_is_said_as_machine_update() {
    let h = hubs();
    h.a.updater.set_results(vec![Some(UpdateResult::Running)]);
    let mut socket = try_connect(&h.a, "since=0", &[("Authorization", &h.a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    assert_eq!(post(&h.a, &h.cookie, r#"{"local":true}"#).status, 202);
    h.a.updater.set_results(vec![Some(up_to_date())]);
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let event = next(&mut socket);
        if event["type"] == "machine.update" {
            assert_eq!(event["machine"], "local", "{event}");
            seen.push(event["data"].clone());
        }
    }
    assert_eq!(
        seen,
        [
            json!({"id": "local", "status": "running"}),
            json!({"id": "local", "status": "up_to_date", "version": "9.9.9"})
        ]
    );
}

#[test]
fn a_new_batch_takes_the_place_of_the_last() {
    let h = hubs();
    h.b.updater.set_results(vec![Some(up_to_date())]);
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    let first = batch_id(&h.a);
    eventually(WITHIN, "the first batch is done", || {
        machine(&machines(&h.a), "m1")["update"] == json!(up_to_date())
    });
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    let second = batch_id(&h.a);
    assert_ne!(first, second);
}

const BATCH: &str = "01JTESTBATCH00000000000000";

/// `A`, about to start again as its update does, with a plan for `m1` (connected to `B` once
/// `A` has started) and `m2` (offline), and `results` as its update's result file. The batch
/// waits for `hold` once the result is taken over.
struct Restarted {
    a: TestCore,
    b: TestCore,
    hold: Arc<Notify>,
}

fn restarted(results: Vec<Option<UpdateResult>>) -> Restarted {
    let mut a = core();
    own_ssh_config(&mut a);
    let b = remote();
    connect_to(&a, "m1", &b);
    add_row(&a, "m2");
    std::fs::write(
        plan_file(&a),
        json!({"batch": BATCH, "machines": ["m1", "m2"]}).to_string(),
    )
    .unwrap();
    a.updater.set_results(results);
    let hold = Arc::new(Notify::new());
    a.hooks_mut().carry_on_hold = Some(hold.clone());
    a.restart();
    // Connected before the connection the core tries on its start has ended, `m1` would be
    // taken offline again by it.
    wait_settled(&a, "m1");
    connect_to(&a, "m1", &b);
    Restarted { a, b, hold }
}

fn done() -> UpdateResult {
    UpdateResult::Done {
        from: Some("0.7.0".into()),
        to: "9.9.9".into(),
    }
}

#[test]
fn after_this_hub_restarted_done_the_batch_goes_on() {
    let r = restarted(vec![Some(done())]);
    let mut socket = try_connect(&r.a, "since=0", &[("Authorization", &r.a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    r.hold.notify_one();
    eventually(WITHIN, "B was asked to update", || {
        r.b.updater.starts() == 1
    });
    let not_connected = json!({
        "id": "m2",
        "status": "failed",
        "step": null,
        "message": "This machine was not connected after the local update.",
        "log": null,
        "kept": null,
        "rollbackFailed": false,
    });
    loop {
        let event = next(&mut socket);
        if event["type"] == "machine.update" && event["data"]["id"] == "m2" {
            assert_eq!(event["data"], not_connected);
            break;
        }
    }
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    eventually(WITHIN, "the batch started", || batch_started(&r.a));
    let list = machines(&r.a);
    assert_eq!(
        list["batch"],
        json!({"id": BATCH, "local": true, "machines": ["m1", "m2"], "started": true})
    );
    assert_eq!(list["local"]["update"], json!(done()));
    let mut m2 = not_connected.clone();
    m2.as_object_mut().unwrap().remove("id");
    assert_eq!(machine(&list, "m2")["update"], m2);
}

#[test]
fn after_this_hub_restarted_without_a_result_the_plan_is_dropped() {
    let r = restarted(vec![]);
    r.hold.notify_one();
    taken_over(&r.a);
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    settle();
    assert_eq!(r.b.updater.starts(), 0);
    assert_eq!(machines(&r.a)["local"]["update"], Value::Null);
    // Nothing is to come: the web app leaves this machine out of the summary.
    eventually(WITHIN, "the batch started", || batch_started(&r.a));
}

#[test]
fn after_this_hub_restarted_failed_the_plan_is_dropped() {
    let r = restarted(vec![Some(failed())]);
    r.hold.notify_one();
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    settle();
    assert_eq!(r.b.updater.starts(), 0);
    let list = machines(&r.a);
    assert_eq!(list["local"]["update"], json!(failed()));
    assert_eq!(machine(&list, "m2")["update"], Value::Null);
}

#[test]
fn after_this_hub_restarted_the_batch_waits_for_the_update_still_running() {
    let r = restarted(vec![Some(UpdateResult::Running)]);
    r.hold.notify_one();
    settle();
    assert_eq!(r.b.updater.starts(), 0);
    assert!(plan_file(&r.a).exists());
    assert_eq!(machines(&r.a)["batch"]["started"], false);
    r.a.updater.set_results(vec![Some(done())]);
    eventually(WITHIN, "B was asked to update", || {
        r.b.updater.starts() == 1
    });
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    eventually(WITHIN, "the batch started", || batch_started(&r.a));
}

#[test]
fn after_a_restart_without_a_plan_nothing_goes_on() {
    let mut a = core();
    let b = remote();
    a.updater.set_results(vec![Some(done())]);
    a.restart();
    taken_over(&a);
    connect_to(&a, "m1", &b);
    settle();
    assert_eq!(b.updater.starts(), 0);
    let list = machines(&a);
    assert_eq!(list["batch"], Value::Null);
    assert_eq!(list["local"]["update"], json!(done()));
}

fn batch_started(c: &TestCore) -> bool {
    machines(c)["batch"]["started"] == true
}

/// `c`'s own `GET /api/hub/update`.
fn own_update(c: &TestCore) -> Value {
    with_token(c, "GET", "/api/hub/update", None).json()
}

/// `m1` of a batch of `m1` and `m2` loses its connection while its update runs; `B2`'s update
/// ends with `done()`.
fn batch_with_m1_lost(h: &Hubs) {
    let r = post(&h.a, &h.cookie, r#"{"machines":["m1","m2"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    eventually(WITHIN, "B and B2 were asked to update", || {
        h.b.updater.starts() == 1 && h.b2.updater.starts() == 1
    });
    let machines_a = h.a.machines();
    h.a.rt.block_on(machines_a.disconnect(
        &"m1".to_string(),
        hub_machines::machines::Reason::Disconnected,
    ));
    h.b2.updater.set_results(vec![Some(done())]);
    eventually(WITHIN, "m2's update ended", || {
        machine(&machines(&h.a), "m2")["update"] == json!(done())
    });
    let list = machines(&h.a);
    assert_eq!(machine(&list, "m1")["update"], Value::Null);
    assert_eq!(list["batch"]["started"], true);
}

#[test]
fn a_machine_of_the_batch_connected_again_gets_the_result_its_remote_core_kept() {
    let h = hubs();
    batch_with_m1_lost(&h);
    // The update ended on B meanwhile.
    h.b.updater.set_results(vec![Some(done())]);
    eventually(WITHIN, "B's update ended", || {
        own_update(&h.b) == json!(done())
    });
    let mut socket = try_connect(&h.a, "since=0", &[("Authorization", &h.a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    connect_to(&h.a, "m1", &h.b);
    loop {
        let event = next(&mut socket);
        // The `running` of the update before the connection was lost comes first.
        if event["type"] == "machine.update"
            && event["data"]["id"] == "m1"
            && event["data"]["status"] != "running"
        {
            let mut expected = json!(done());
            expected["id"] = json!("m1");
            assert_eq!(event["data"], expected);
            break;
        }
    }
    assert_eq!(machine(&machines(&h.a), "m1")["update"], json!(done()));
}

#[test]
fn a_machine_of_the_batch_whose_remote_core_kept_no_result_stays_without_one() {
    let mut h = hubs();
    batch_with_m1_lost(&h);
    // B started over without the update's result.
    h.b.updater.set_results(vec![]);
    h.b.restart();
    taken_over(&h.b);
    assert_eq!(own_update(&h.b), Value::Null);
    connect_to(&h.a, "m1", &h.b);
    // Long enough for the question to B to have been answered; nothing is expected to come.
    settle();
    let list = machines(&h.a);
    assert_eq!(machine(&list, "m1")["update"], Value::Null);
    assert_eq!(machine(&list, "m1")["state"], "connected");
    assert_eq!(list["batch"]["started"], true);
}
