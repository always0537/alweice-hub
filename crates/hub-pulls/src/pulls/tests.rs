use hub_base::testing::START;
use serde_json::{Value, json};

use crate::CallError;
use crate::rig::{Rig, keys, until};
use crate::testing::{FakeCalls, Held, LIST, ONE, TWO, listed};

const TOO_OFTEN: &str = "It was asked too often. The Hub tries again in 5 minutes.";

fn signed_in_to_one() -> Rig {
    let calls = FakeCalls::default();
    calls.set_sign_in("one", Some(1));
    calls.answer("one", LIST, listed(&[(1, 10)]));
    Rig::new(&[&ONE], calls)
}

fn unreachable() -> CallError {
    CallError::Unreachable("The connection failed.".to_string())
}

#[tokio::test]
async fn the_list() {
    let calls = FakeCalls::default();
    for (service, pulls) in [("one", [(1, 10), (2, 30)]), ("two", [(3, 20), (4, 30)])] {
        calls.set_sign_in(service, Some(1));
        calls.answer(service, LIST, listed(&pulls));
    }
    let rig = Rig::new(&[&ONE, &TWO], calls);
    let host = |id: &str, name: &str, read_at: Value| json!({ "id": id, "name": name, "readAt": read_at, "problem": null });
    let unread = json!([
        host("one", "One", Value::Null),
        host("two", "Two", Value::Null)
    ]);
    let before = json!({ "updating": false, "hosts": unread, "pulls": [] });
    assert_eq!(rig.list(), before);

    let held = ["one", "two"].map(|service| rig.calls.hold_next(service));
    rig.pulls.refresh(45);
    let during = json!({ "updating": true, "hosts": unread, "pulls": [] });
    assert_eq!(rig.list(), during);
    assert_eq!(rig.bus.seq(), 0);

    held.iter().for_each(Held::release);
    let after = rig.updated().await;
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
    let mut events = rig.bus.subscribe(0, None);
    assert_eq!(events.next().await.unwrap().data["seq"], 2);
    for _ in 0..2 {
        let event = events.next().await.unwrap();
        assert_eq!(
            (event.kind.as_str(), &event.data),
            ("pulls.changed", &json!({}))
        );
    }
}

#[tokio::test]
async fn how_often_it_updates() {
    let rig = signed_in_to_one();
    let asked = || rig.calls.asked().len();
    rig.pulls.refresh(45);
    rig.updated().await;
    assert_eq!((asked(), rig.bus.seq()), (1, 1));

    rig.clock.advance(30);
    rig.pulls.refresh(45);
    assert_eq!(rig.list()["updating"], false);

    rig.clock.advance(20);
    let held = rig.calls.hold_next("one");
    rig.pulls.refresh(45);
    rig.asked(2).await;
    rig.pulls.refresh(0);
    assert_eq!(rig.list()["updating"], true);
    held.release();
    let list = rig.updated().await;
    assert_eq!(list["hosts"][0]["readAt"], START + 50);
    assert_eq!((asked(), rig.bus.seq()), (2, 1));

    rig.update().await;
    assert_eq!((asked(), rig.bus.seq()), (3, 1));
}

#[tokio::test]
async fn one_host_fails() {
    let calls = FakeCalls::default();
    for service in ["one", "two"] {
        calls.set_sign_in(service, Some(1));
        calls.answer(service, LIST, listed(&[(1, 10)]));
    }
    let rig = Rig::new(&[&ONE, &TWO], calls);
    rig.update().await;
    rig.clock.advance(60);
    rig.calls.fail("one", LIST, unreachable());
    rig.calls.answer("two", LIST, listed(&[(2, 20)]));
    let list = rig.update().await;
    assert_eq!(keys(&list), ["two:acme/web-app:2", "one:acme/web-app:1"]);
    let [one, two] = [&list["hosts"][0], &list["hosts"][1]];
    assert_eq!(one["problem"], "The connection failed.");
    assert_eq!(one["readAt"], START);
    assert_eq!(two["problem"], Value::Null);
    assert_eq!(two["readAt"], START + 60);
}

#[tokio::test]
async fn the_sign_in_changes() {
    let rig = signed_in_to_one();
    let is_gone = || rig.list()["hosts"] == json!([]);
    rig.update().await;
    let events = rig.bus.seq();

    rig.calls.set_sign_in("one", None);
    until("the end of the list", is_gone).await;
    assert!(rig.keys().is_empty());
    assert_eq!(rig.bus.seq(), events + 1);
    assert_eq!(rig.calls.asked().len(), 1);

    rig.calls.set_sign_in("one", Some(2));
    until("the update", || rig.keys() == ["one:acme/web-app:1"]).await;
    let held = rig.calls.hold_next("one");
    rig.calls.answer("one", LIST, listed(&[(2, 20)]));
    rig.calls.set_sign_in("one", Some(3));
    rig.asked(3).await;
    let list = rig.list();
    assert_eq!((keys(&list).len(), &list["updating"]), (0, &json!(true)));
    held.release();
    assert_eq!(keys(&rig.updated().await), ["one:acme/web-app:2"]);

    let late = rig.calls.hold_next("one");
    rig.calls.answer("one", LIST, listed(&[(9, 90)]));
    rig.pulls.refresh(0);
    rig.asked(4).await;
    rig.calls.set_sign_in("one", None);
    until("the end of the list", is_gone).await;
    rig.calls.answer("one", LIST, listed(&[(3, 30)]));
    rig.calls.set_sign_in("one", Some(4));
    until("the update", || rig.keys() == ["one:acme/web-app:3"]).await;
    let events = rig.bus.seq();
    late.release();
    rig.update().await;
    assert_eq!(rig.keys(), ["one:acme/web-app:3"]);
    assert_eq!(rig.bus.seq(), events);
}

#[tokio::test]
async fn other_changes_of_the_services_do_nothing() {
    let calls = FakeCalls::default();
    calls.set_sign_in("one", Some(1));
    calls.answer("one", LIST, listed(&[(1, 10)]));
    calls.answer("two", LIST, listed(&[(2, 20)]));
    let rig = Rig::new(&[&ONE, &TWO], calls);
    rig.update().await;
    let of_one = || rig.list()["hosts"][0].clone();
    let before = of_one();
    rig.clock.advance(60);
    rig.calls.set_sign_in("two", Some(1));
    until("the update of the other", || rig.keys().len() == 2).await;
    assert_eq!(of_one(), before);
    let asked = rig.calls.asked().into_iter().map(|asked| asked.service);
    assert_eq!(asked.collect::<Vec<_>>(), ["one", "two"]);
}

#[tokio::test]
async fn signing_out_of_one_keeps_the_other() {
    let calls = FakeCalls::default();
    for (service, number) in [("one", 1), ("two", 2)] {
        calls.set_sign_in(service, Some(1));
        calls.answer(service, LIST, listed(&[(number, 10)]));
    }
    let rig = Rig::new(&[&ONE, &TWO], calls);
    let of_two = rig.update().await["hosts"][1].take();
    rig.calls.set_sign_in("one", None);
    until("one list to go", || rig.keys().len() == 1).await;
    assert_eq!(rig.keys(), ["two:acme/web-app:2"]);
    assert_eq!(rig.list()["hosts"], json!([of_two]));
    assert_eq!(rig.calls.asked().len(), 2);
}

#[tokio::test]
async fn asked_too_often() {
    let rig = signed_in_to_one();
    rig.update().await;
    let too_many = CallError::Refused {
        status: Some(429),
        said: "Slow down".to_string(),
    };
    rig.calls.fail("one", LIST, too_many);
    let list = rig.update().await;
    assert_eq!(list["hosts"][0]["problem"], TOO_OFTEN);
    assert_eq!(keys(&list), ["one:acme/web-app:1"]);
    rig.calls.answer("one", LIST, listed(&[]));

    rig.clock.advance(5 * 60 - 1);
    rig.pulls.refresh(0);
    assert_eq!(rig.list()["updating"], false);
    assert_eq!(rig.calls.asked().len(), 2);

    rig.clock.advance(1);
    let list = rig.update().await;
    assert_eq!(rig.calls.asked().len(), 3);
    assert_eq!(list["hosts"][0]["problem"], Value::Null);
    assert!(keys(&list).is_empty());
}

#[tokio::test]
async fn when_the_page_is_told() {
    let rig = signed_in_to_one();
    rig.calls.answer("one", LIST, listed(&[]));
    rig.update().await;
    assert_eq!(rig.bus.seq(), 1);
    rig.calls.fail("one", LIST, unreachable());
    rig.update().await;
    assert_eq!(rig.bus.seq(), 2);
    rig.update().await;
    assert_eq!(rig.bus.seq(), 2);
    rig.calls.answer("one", LIST, listed(&[]));
    rig.update().await;
    assert_eq!(rig.bus.seq(), 3);
}
