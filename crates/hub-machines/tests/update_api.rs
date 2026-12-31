#![cfg(feature = "testing")]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::machines::{browser, connect_to, eventually, free_port, with_token};
use common::{JSON, Resp, TestCore, live, next, sign_in, try_connect};
use hub_machines::machines::MachineState;
use hub_machines::self_update::{StartFailure, UpdateResult};
use serde_json::{Value, json};
use tokio::sync::Notify;

const WITHIN: Duration = Duration::from_secs(20);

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

fn signed_in(c: &TestCore) -> String {
    c.set_password(live::PASSWORD);
    sign_in(c)
}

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

fn remote() -> TestCore {
    let b = core();
    b.updater.set_results(vec![Some(UpdateResult::INSTALLING)]);
    b
}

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

fn own_ssh_config(c: &mut TestCore) {
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.hooks_mut().ssh_config = Some(config);
}

fn add_offline(c: &mut TestCore, id: &str) {
    add_row(c, id);
    own_ssh_config(c);
    c.restart();
    taken_over(c);
    wait_settled(c, id);
}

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
    assert_eq!(h.a.updater.prepares(), 0);
    assert!(!plan_file(&h.a).exists());
}

#[test]
fn only_an_unlocked_browser_may_say_now_or_cancel() {
    let h = hubs();
    let body = Some(r#"{"machine":"local"}"#);
    for path in ["/api/update/now", "/api/update/cancel"] {
        let r = with_token(&h.a, "POST", path, body);
        assert_error(&r, 403, "BROWSER_ONLY");
        assert_eq!(h.a.req("POST", path, &[JSON], body).status, 401);
        let r = browser(&h.a, &h.cookie, "POST", path, body);
        assert_error(&r, 409, "NOT_WAITING");
        let forwarded = format!("/api/machines/m1{path}");
        let r = browser(&h.a, &h.cookie, "POST", &forwarded, body);
        assert_error(&r, 404, "NOT_FORWARDED");
    }
    let r = browser(&h.a, &h.cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for path in ["/api/update/now", "/api/update/cancel"] {
        let r = browser(&h.a, &h.cookie, "POST", path, body);
        assert_error(&r, 423, "LOCKED");
    }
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
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(b.updater.prepares(), 0);
    assert_eq!(a.updater.prepares(), 0);
    assert_eq!(machines(&a)["batch"], Value::Null);
}

#[test]
fn remote_machines_update_together() {
    let h = hubs();
    let r = post(&h.a, &h.cookie, r#"{"local":false,"machines":["m1","m2"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"local": false, "machines": ["m1", "m2"]}));
    eventually(WITHIN, "B and B2 were asked to update", || {
        h.b.updater.prepares() == 1 && h.b2.updater.prepares() == 1
    });
    assert_eq!(h.a.updater.prepares(), 0);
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
    assert_eq!(
        machine(&list, "m1")["update"],
        json!({"status": "running", "phase": "preparing"})
    );
}

fn plan(c: &TestCore) -> Option<Value> {
    let text = std::fs::read_to_string(plan_file(c)).ok()?;
    Some(serde_json::from_str(&text).unwrap())
}

fn batch_id(c: &TestCore) -> String {
    machines(c)["batch"]["id"].as_str().unwrap().to_string()
}

fn behind(h: &Hubs) {
    h.a.updater
        .set_results(vec![Some(UpdateResult::INSTALLING)]);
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

fn settle() {
    std::thread::sleep(Duration::from_secs(2));
}

#[test]
fn this_hub_alone_updates_whatever_latest_says() {
    let h = hubs();
    h.a.updater
        .set_ready("9.9.9", vec![Some(UpdateResult::INSTALLING)]);
    let r = post(&h.a, &h.cookie, r#"{"local":true,"machines":[]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"local": true, "machines": []}));
    assert_eq!(h.a.updater.prepares(), 1);
    eventually(WITHIN, "the install", || h.a.updater.installs() == 1);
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
        h.b.updater.prepares() == 1
    });
    assert!(!plan_file(&h.a).exists());
    let list = machines(&h.a);
    assert_eq!(list["local"]["update"], json!(up_to_date()));
    assert_eq!(list["batch"]["started"], true);
    assert_eq!(
        machine(&list, "m1")["update"],
        json!({"status": "running", "phase": "preparing"})
    );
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
    assert_eq!(h.b.updater.prepares(), 0);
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
    h.a.updater
        .set_results(vec![Some(UpdateResult::INSTALLING)]);
    assert_eq!(post(&h.a, &h.cookie, r#"{"local":true}"#).status, 202);
    eventually(WITHIN, "this Hub installs", || {
        machines(&h.a)["local"]["update"]["phase"] == "installing"
    });
    let r = post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    settle();
    assert_eq!(h.b.updater.prepares(), 0);
}

#[test]
fn this_hub_waits_for_the_remote_updates() {
    let h = hubs();
    assert_eq!(post(&h.a, &h.cookie, r#"{"machines":["m1"]}"#).status, 202);
    eventually(WITHIN, "B installs", || {
        h.a.machines().is_updating(&"m1".to_string())
    });
    let r = post(&h.a, &h.cookie, r#"{"local":true,"machines":[]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    h.a.updater.set_latest(Some("9.9.9"));
    let r = post(&h.a, &h.cookie, r#"{"machines":["m2"]}"#);
    assert_error(&r, 409, "UPDATE_RUNNING");
    assert_eq!(h.a.updater.prepares(), 0);
    assert_eq!(h.b2.updater.prepares(), 0);
}

#[test]
fn this_hubs_update_is_said_as_machine_update() {
    let h = hubs();
    h.a.updater
        .set_results(vec![Some(UpdateResult::INSTALLING)]);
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
            json!({"id": "local", "status": "running", "phase": "preparing"}),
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
        r.b.updater.prepares() == 1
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
    assert_eq!(r.b.updater.prepares(), 0);
    assert_eq!(machines(&r.a)["local"]["update"], Value::Null);
    eventually(WITHIN, "the batch started", || batch_started(&r.a));
}

#[test]
fn after_this_hub_restarted_failed_the_plan_is_dropped() {
    let r = restarted(vec![Some(failed())]);
    r.hold.notify_one();
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    settle();
    assert_eq!(r.b.updater.prepares(), 0);
    let list = machines(&r.a);
    assert_eq!(list["local"]["update"], json!(failed()));
    assert_eq!(machine(&list, "m2")["update"], Value::Null);
}

#[test]
fn after_this_hub_restarted_the_batch_waits_for_the_update_still_running() {
    let r = restarted(vec![Some(UpdateResult::INSTALLING)]);
    r.hold.notify_one();
    settle();
    assert_eq!(r.b.updater.prepares(), 0);
    assert!(plan_file(&r.a).exists());
    assert_eq!(machines(&r.a)["batch"]["started"], false);
    r.a.updater.set_results(vec![Some(done())]);
    eventually(WITHIN, "B was asked to update", || {
        r.b.updater.prepares() == 1
    });
    eventually(WITHIN, "the plan is gone", || !plan_file(&r.a).exists());
    eventually(WITHIN, "the batch started", || batch_started(&r.a));
}

fn batch_started(c: &TestCore) -> bool {
    machines(c)["batch"]["started"] == true
}

fn own_update(c: &TestCore) -> Value {
    with_token(c, "GET", "/api/hub/update", None).json()
}

fn batch_with_m1_lost(h: &Hubs) {
    let r = post(&h.a, &h.cookie, r#"{"machines":["m1","m2"]}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    eventually(WITHIN, "B and B2 were asked to update", || {
        h.b.updater.prepares() == 1 && h.b2.updater.prepares() == 1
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
    h.b.updater.set_results(vec![Some(done())]);
    eventually(WITHIN, "B's update ended", || {
        own_update(&h.b) == json!(done())
    });
    let mut socket = try_connect(&h.a, "since=0", &[("Authorization", &h.a.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    connect_to(&h.a, "m1", &h.b);
    loop {
        let event = next(&mut socket);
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
    h.b.updater.set_results(vec![]);
    h.b.restart();
    taken_over(&h.b);
    assert_eq!(own_update(&h.b), Value::Null);
    connect_to(&h.a, "m1", &h.b);
    settle();
    let list = machines(&h.a);
    assert_eq!(machine(&list, "m1")["update"], Value::Null);
    assert_eq!(machine(&list, "m1")["state"], "connected");
    assert_eq!(list["batch"]["started"], true);
}
