#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::live::PASSWORD;
use common::machines::{browser, connect_to, eventually};
use common::push::{PushService, topic, turned_on};
use common::{Resp, TestCore};
use hub_core::push_testing::TestBrowser;
use serde_json::{Value, json};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

struct Two {
    a: TestCore,
    b: TestCore,
    service: PushService,
    cookie: String,
    browser: TestBrowser,
}

fn two(delay: Option<Duration>) -> Two {
    let mut a = core();
    let b = core();
    if delay.is_some() {
        a.transfer_item_delay = delay;
        a.restart();
    }
    connect_to(&a, "m1", &b);
    let service = PushService::start();
    let (cookie, browser) = turned_on(&a, &service, "a");
    Two {
        a,
        b,
        service,
        cookie,
        browser,
    }
}

impl Two {
    fn post(&self, path: &str, body: &Value) -> Resp {
        browser(&self.a, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    fn listed(&self) -> Vec<Value> {
        let r = browser(&self.a, &self.cookie, "GET", "/api/transfers", None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["transfers"].as_array().unwrap().clone()
    }

    fn files(&self, name: &str, n: usize) -> String {
        let dir = self.a.home().join(name);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..n {
            fs::write(dir.join(format!("f{i}")), format!("file {i}")).unwrap();
        }
        s(&dir)
    }

    fn dest(&self, name: &str) -> String {
        let dest = self.b.home().join(name);
        fs::create_dir_all(&dest).unwrap();
        s(&dest)
    }

    fn start(&self, paths: &[&str], dest: &str) -> String {
        let r = self.post(
            "/api/transfers/plan",
            &json!({"op": "copy", "from": "local", "paths": paths, "to": "m1", "dest": dest}),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let plan = r.json()["plan"].clone();
        let r = self.post("/api/transfers", &json!({"plan": plan, "answers": {}}));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["transfer"]["id"].as_str().unwrap().to_string()
    }

    fn ended(&self, id: &str, secs: u64) -> Value {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            let found = self.listed().into_iter().find(|t| t["id"] == id).unwrap();
            if !found["ended"].is_null() {
                return found;
            }
            assert!(Instant::now() < until, "{found}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn pushed(&self, id: &str) -> Value {
        let got = self.service.next();
        assert_eq!(
            got.header("Topic"),
            Some(topic(&format!("transfer-{id}")).as_str())
        );
        let payload = got.payload(&self.browser);
        assert_eq!(payload["kind"], "transfer", "{payload}");
        assert_eq!(payload["id"], id, "{payload}");
        payload
    }
}

#[test]
fn a_transfer_that_ends_is_pushed() {
    let t = two(None);
    let src = t.files("data", 2);
    let dest = t.dest("in");
    let id = t.start(&[&src], &dest);
    assert_eq!(t.ended(&id, 60)["state"], "done");
    let payload = t.pushed(&id);
    assert_eq!(
        payload,
        json!({"v": 1, "kind": "transfer", "event": "done", "id": id, "name": "data",
               "to": "box-m1"})
    );
    let gone = s(&t.a.home().join("gone"));
    let id = t.start(&[&src, &gone], &t.dest("again"));
    assert_eq!(t.ended(&id, 60)["state"], "partial");
    let payload = t.pushed(&id);
    assert_eq!(
        payload,
        json!({"v": 1, "kind": "transfer", "event": "partial", "id": id, "name": "data",
               "to": "box-m1", "failed": 1})
    );
}

#[test]
fn a_transfer_cancelled_is_not_pushed() {
    let t = two(Some(Duration::from_secs(2)));
    let src = t.files("data", 2);
    let dest = t.dest("in");
    let id = t.start(&[&src], &dest);
    let r = t.post(&format!("/api/transfers/{id}/cancel"), &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["transfer"]["state"], "cancelled");
    let next = t.start(&[&src], &t.dest("next"));
    assert_eq!(t.ended(&next, 60)["state"], "done");
    assert_eq!(t.pushed(&next)["event"], "done");
}

#[test]
fn a_stuck_transfer_is_pushed_with_why_it_waits() {
    let mut t = two(Some(Duration::from_secs(1)));
    let src = t.files("data", 4);
    let dest = t.dest("in");
    let id = t.start(&[&src], &dest);
    t.a.restart();
    (t.cookie, t.browser) = turned_on(&t.a, &t.service, "a");
    eventually(Duration::from_secs(30), "the transfer waits", || {
        t.listed()
            .iter()
            .any(|x| x["id"] == id && x["state"] == "waiting")
    });
    t.a.notify_stuck_for_test(&id);
    let payload = t.pushed(&id);
    assert_eq!(
        payload,
        json!({"v": 1, "kind": "transfer", "event": "stuck", "id": id, "name": "data",
               "to": "box-m1",
               "wait": {"machine": "box-m1", "why": "offline", "need": null}})
    );
}
