#![cfg(feature = "testing")]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::machines::{browser, connect_to, eventually, free_port, with_token};
use common::{JSON, Resp, TestCore, live, next, sign_in, try_connect};
use hub_machines::machines::MachineState;
use hub_machines::self_update::UpdateResult;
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
    _b: [TestCore; 2],
    cookie: String,
}

fn hubs() -> Hubs {
    let a = core();
    let (b, b2) = (remote(), remote());
    connect_to(&a, "m1", &b);
    connect_to(&a, "m2", &b2);
    let cookie = signed_in(&a);
    let _b = [b, b2];
    Hubs { a, _b, cookie }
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

fn batch_started(c: &TestCore) -> bool {
    machines(c)["batch"]["started"] == true
}
