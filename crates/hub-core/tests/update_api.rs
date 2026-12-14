//! Updating hubs from the browser (PRD-35 C4): `GET /api/machines`' versions and updates,
//! `POST /api/update`, and an update batch carried on after this hub restarts. This core `A`
//! updates itself through its fake `Updater`; its machines `m1`, `m2` are other cores in this
//! process (`connect_to`), each updated through its own fake `Updater`.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::{connect_to, with_token};
use common::{TestCore, next, try_connect};
use serde_json::{Value, json};

/// A core that has taken over the result of the core before it (none): a result the test sets
/// later would otherwise be taken for one left behind.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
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
        json!({"version": version(&a), "api": 1, "update": null, "hasUpdate": false})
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
