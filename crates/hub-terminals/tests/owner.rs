#![cfg(feature = "testing")]

mod common;

use common::*;
use hub_base::caller::Launch;
use serde_json::{Value, json};

fn launch_of(r: &Resp, terminal: &Value) -> String {
    let header = r.header("x-alweice-launch").expect("a launch");
    let (of, launch) = header.split_once(':').unwrap();
    assert_eq!(of, id(terminal));
    launch.to_string()
}

fn label(launch: &str) -> Value {
    json!(Launch::from_header(launch).label())
}

#[test]
fn the_one_who_started_it_owns_it() {
    let c = start();
    let work = c.work("work");
    let r = c.ask("POST", TERMINALS, new(&work));
    assert_eq!((r.status, &r.json()["owner"]), (201, &json!("self")));
    assert_eq!(r.header("x-alweice-launch"), None);

    let r = from_a_hub(&c, "POST", TERMINALS, "", new(&work));
    let terminal = r.json();
    let launch = launch_of(&r, &terminal);
    assert_eq!((r.status, &terminal["owner"]), (201, &label(&launch)));
    assert_eq!(c.find(id(&terminal))["owner"], terminal["owner"]);
}

#[test]
fn taking_over_changes_the_owner() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let path = format!("{}/take-over", path_of(&terminal));
    let by_a_hub = |launch: &str| {
        let r = from_a_hub(&c, "POST", &path, launch, json!({}));
        assert_eq!(r.status, 200, "{}", r.body);
        let launch = launch_of(&r, &terminal);
        assert_eq!(r.json()["owner"], label(&launch));
        assert_eq!(c.find(id(&terminal))["owner"], label(&launch));
        launch
    };
    let first = by_a_hub("");
    assert_eq!(by_a_hub(&first), first);
    assert_ne!(by_a_hub("another"), first);

    let r = c.ask("POST", &path, json!({}));
    assert_eq!((r.status, &r.json()["owner"]), (200, &json!("self")));
    assert_eq!(r.header("x-alweice-launch"), None);

    let r = c.ask("POST", "/api/terminals/nope/take-over", json!({}));
    let message = "That terminal no longer exists.";
    assert_error(&r, 404, "TERMINAL_NOT_FOUND", message);
    assert_eq!(c.shell(0).ends(), 0);
}
