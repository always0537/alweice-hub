#![cfg(feature = "testing")]

mod common;

use common::*;
use hub_base::paths::{Forward, PathRules};
use serde_json::{Value, json};

const TOO_OFTEN: &str = "It was asked too often. The Hub tries again in 5 minutes.";

const BUILT: [(&str, &str); 2] = [("GET", PULLS), ("POST", "/api/pulls/refresh")];

const PLANNED: [(&str, &str); 3] = [
    ("GET", "/api/pulls/details?key=one:acme/web-app:1"),
    ("POST", "/api/pulls/merge"),
    ("POST", "/api/pulls/approve"),
];

fn signed_in_to_one() -> Hub {
    let calls = FakeCalls::default();
    calls.set_sign_in("one", Some(1));
    calls.answer("one", LIST, listed(&[(1, 10)]));
    Hub::start(&[&ONE], calls)
}

fn unreachable() -> CallError {
    CallError::Unreachable("The connection failed.".to_string())
}

#[test]
fn only_a_browser_signed_in_here() {
    let hub = signed_in_to_one();
    let body = Some("{\"maxAge\":0}");
    let all = || BUILT.iter().chain(&PLANNED);
    for (method, path) in all() {
        let r = hub.core.req(method, path, &[JSON], body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
    let bearer = hub.core.bearer();
    let headers = [("Authorization", bearer.as_str()), JSON];
    for (method, path) in BUILT {
        for via in [&[][..], &[("x-alweice-via", "browser")]] {
            let headers = [&headers, via].concat();
            let r = hub.core.req(method, path, &headers, body);
            let message = "This is only for a signed-in browser.";
            assert_error(&r, 403, "BROWSER_ONLY", message);
        }
    }
    let r = browser(&hub.core, &hub.cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path) in all() {
        let r = browser(&hub.core, &hub.cookie, method, path, body);
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
    assert!(hub.calls.asked().is_empty());

    let rules = PathRules::new(hub_pulls::rules());
    for (_, path) in all() {
        let path = path.split('?').next().unwrap();
        assert_eq!(rules.forward_of(path), Forward::Refused, "{path}");
    }
}

#[test]
fn nothing_without_a_sign_in() {
    let hub = Hub::start(&[&ONE, &TWO], FakeCalls::default());
    let nothing = json!({ "updating": false, "hosts": [], "pulls": [] });
    assert_eq!(hub.list(), nothing);
    hub.refresh(0);
    assert_eq!(hub.list(), nothing);
    assert!(hub.calls.asked().is_empty());
}

#[test]
fn the_list() {
    let calls = FakeCalls::default();
    for (service, pulls) in [("one", [(1, 10), (2, 30)]), ("two", [(3, 20), (4, 30)])] {
        calls.set_sign_in(service, Some(1));
        calls.answer(service, LIST, listed(&pulls));
    }
    let hub = Hub::start(&[&ONE, &TWO], calls);
    let host = |id: &str, name: &str, read_at: Value| json!({ "id": id, "name": name, "readAt": read_at, "problem": null });
    let unread = json!([
        host("one", "One", Value::Null),
        host("two", "Two", Value::Null)
    ]);
    let before = json!({ "updating": false, "hosts": unread, "pulls": [] });
    assert_eq!(hub.list(), before);
    assert!(hub.calls.asked().is_empty());

    let held = ["one", "two"].map(|service| hub.calls.hold_next(service));
    hub.refresh(45);
    let during = json!({ "updating": true, "hosts": unread, "pulls": [] });
    assert_eq!(hub.list(), during);
    assert_eq!(hub.events(), 0);

    held.iter().for_each(Held::release);
    let after = hub.wait_until_updated();
    let read = json!([
        host("one", "One", START.into()),
        host("two", "Two", START.into())
    ]);
    assert_eq!(after["hosts"], read);
    assert_eq!(
        keys(&after),
        [
            "one:acme/web-app:2",
            "two:acme/web-app:4",
            "two:acme/web-app:3",
            "one:acme/web-app:1"
        ]
    );
    assert_eq!(
        after["pulls"][0],
        json!({
            "key": "one:acme/web-app:2", "host": "one", "repo": "web-app", "number": 2,
            "title": "Change 2", "author": "Ann", "url": null, "updatedAt": 30, "mine": false,
            "head": null, "merge": "yes", "reasons": [], "said": null, "build": null,
            "canApprove": false, "methods": [], "canDeleteBranch": false, "target": null,
            "people": [],
        })
    );
    assert_eq!(hub.events(), 2);
}

#[test]
fn how_often_it_updates() {
    let hub = signed_in_to_one();
    let asked = || hub.calls.asked().len();
    hub.refresh(45);
    hub.wait_until_updated();
    assert_eq!((asked(), hub.events()), (1, 1));

    hub.core.clock.advance(30);
    hub.refresh(45);
    assert_eq!(hub.list()["updating"], false);
    assert_eq!(asked(), 1);

    hub.core.clock.advance(20);
    let held = hub.calls.hold_next("one");
    hub.refresh(45);
    hub.wait_until_asked(2);
    hub.refresh(0);
    assert_eq!(hub.list()["updating"], true);
    held.release();
    let list = hub.wait_until_updated();
    assert_eq!(list["hosts"][0]["readAt"], START + 50);
    assert_eq!((asked(), hub.events()), (2, 1));

    hub.update();
    assert_eq!((asked(), hub.events()), (3, 1));

    for body in [
        "{}",
        "{\"maxAge\":-1}",
        "{\"maxAge\":1.5}",
        "{\"maxAge\":\"45\"}",
        "{\"maxAge\":null}",
    ] {
        let r = hub.post_refresh(body);
        assert_error(
            &r,
            400,
            "BAD_REQUEST",
            "\"maxAge\" must be a number of seconds.",
        );
    }
    assert_eq!(hub.list()["updating"], false);
    assert_eq!(asked(), 3);
}

#[test]
fn one_host_fails() {
    let calls = FakeCalls::default();
    for service in ["one", "two"] {
        calls.set_sign_in(service, Some(1));
        calls.answer(service, LIST, listed(&[(1, 10)]));
    }
    let hub = Hub::start(&[&ONE, &TWO], calls);
    hub.update();
    hub.core.clock.advance(60);
    hub.calls.fail("one", LIST, unreachable());
    hub.calls.answer("two", LIST, listed(&[(2, 20)]));
    let list = hub.update();
    assert_eq!(keys(&list), ["two:acme/web-app:2", "one:acme/web-app:1"]);
    let [one, two] = [&list["hosts"][0], &list["hosts"][1]];
    assert_eq!(one["problem"], "The connection failed.");
    assert_eq!(one["readAt"], START);
    assert_eq!(two["problem"], Value::Null);
    assert_eq!(two["readAt"], START + 60);
}

#[test]
fn the_sign_in_changes() {
    let hub = signed_in_to_one();
    let is_gone = || hub.list()["hosts"] == json!([]);
    hub.update();
    let events = hub.events();

    hub.calls.set_sign_in("one", None);
    wait_until("the pull requests to go", is_gone);
    assert!(hub.keys().is_empty());
    assert_eq!(hub.events(), events + 1);
    assert_eq!(hub.calls.asked().len(), 1);

    hub.calls.set_sign_in("one", Some(2));
    wait_until("the update", || hub.keys() == ["one:acme/web-app:1"]);
    let held = hub.calls.hold_next("one");
    hub.calls.answer("one", LIST, listed(&[(2, 20)]));
    hub.calls.set_sign_in("one", Some(3));
    hub.wait_until_asked(3);
    let list = hub.list();
    assert_eq!((keys(&list).len(), &list["updating"]), (0, &json!(true)));
    held.release();
    assert_eq!(keys(&hub.wait_until_updated()), ["one:acme/web-app:2"]);

    let late = hub.calls.hold_next("one");
    hub.calls.answer("one", LIST, listed(&[(9, 90)]));
    hub.refresh(0);
    hub.wait_until_asked(4);
    hub.calls.set_sign_in("one", None);
    wait_until("the pull requests to go", is_gone);
    hub.calls.answer("one", LIST, listed(&[(3, 30)]));
    hub.calls.set_sign_in("one", Some(4));
    wait_until("the update", || hub.keys() == ["one:acme/web-app:3"]);
    let events = hub.events();
    late.release();
    hub.update();
    assert_eq!(hub.keys(), ["one:acme/web-app:3"]);
    assert_eq!(hub.events(), events);
}

#[test]
fn other_changes_of_the_services_do_nothing() {
    let calls = FakeCalls::default();
    calls.set_sign_in("one", Some(1));
    calls.answer("one", LIST, listed(&[(1, 10)]));
    calls.answer("two", LIST, listed(&[(2, 20)]));
    let hub = Hub::start(&[&ONE, &TWO], calls);
    hub.update();
    let of_one = || hub.list()["hosts"][0].clone();
    let before = of_one();
    hub.core.clock.advance(60);
    hub.calls.set_sign_in("two", Some(1));
    wait_until("the update of the other", || hub.keys().len() == 2);
    assert_eq!(of_one(), before);
    let asked = hub.calls.asked().into_iter().map(|asked| asked.service);
    assert_eq!(asked.collect::<Vec<_>>(), ["one", "two"]);
}

#[test]
fn asked_too_often() {
    let hub = signed_in_to_one();
    hub.update();
    let too_many = CallError::Refused {
        status: Some(429),
        said: "Slow down".to_string(),
    };
    hub.calls.fail("one", LIST, too_many);
    let list = hub.update();
    assert_eq!(list["hosts"][0]["problem"], TOO_OFTEN);
    assert_eq!(keys(&list), ["one:acme/web-app:1"]);
    hub.calls.answer("one", LIST, listed(&[]));

    hub.core.clock.advance(5 * 60 - 1);
    hub.refresh(0);
    assert_eq!(hub.list()["updating"], false);
    assert_eq!(hub.calls.asked().len(), 2);

    hub.core.clock.advance(1);
    hub.unlock();
    let list = hub.update();
    assert_eq!(hub.calls.asked().len(), 3);
    assert_eq!(list["hosts"][0]["problem"], Value::Null);
    assert!(keys(&list).is_empty());
}

#[test]
fn when_the_page_is_told() {
    let hub = signed_in_to_one();
    hub.calls.answer("one", LIST, listed(&[]));
    hub.update();
    assert_eq!(hub.events(), 1);
    hub.calls.fail("one", LIST, unreachable());
    hub.update();
    assert_eq!(hub.events(), 2);
    hub.update();
    assert_eq!(hub.events(), 2);
    hub.calls.answer("one", LIST, listed(&[]));
    hub.update();
    assert_eq!(hub.events(), 3);
}
