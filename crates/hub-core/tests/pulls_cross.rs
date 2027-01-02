#![cfg(feature = "test-hooks")]

mod common;

use common::live::PASSWORD;
use common::{TestCore, next, sign_in, try_connect};
use hub_base::testing::{browser, wait_until};
use hub_pulls::testing::answer_with;
use hub_services::testing::{FakeService, Reply, Step, first_account};
use serde_json::{Value, json};

const SERVICE: &str = "bitbucket";

fn answer_the_first_update(fake: &FakeService) {
    let row = json!({
        "id": 419,
        "title": "Fix login timeout",
        "updated_on": "2026-12-30T10:00:00+00:00",
        "author": { "display_name": "Ann", "account_id": "ann" },
        "links": { "html": { "href": "https://bitbucket.org/acme/web-app/pull-requests/419" } },
    });
    for data in [
        json!({ "accountId": "me" }),
        json!({ "values": [{ "slug": "acme" }] }),
        json!({ "values": [row] }),
        json!({ "values": [] }),
        json!({ "values": [] }),
    ] {
        fake.answer_next(Step::Call, Reply::Result(answer_with(data)));
    }
    let commit = json!({
        "source": { "commit": { "hash": "5842fd26aaaa" } },
        "destination": { "branch": { "name": "master" } },
    });
    let statuses = json!({ "values": [{ "state": "SUCCESSFUL" }] });
    for answer in [commit, statuses] {
        fake.answer_next(Step::Api, Reply::Result(answer));
    }
}

#[test]
fn with_the_sign_in_of_services() {
    let fake = FakeService::start();
    let mut c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c.services = Some(vec![fake.service_with_api(SERVICE)]);
    c.restart();
    let cookie = sign_in(&c);
    let mut said = String::new();
    let mut list = || -> Value {
        let r = browser(&c, &cookie, "GET", "/api/pulls", None);
        assert_eq!(r.status, 200, "{}", r.body);
        said += &format!("{:?} {}\n", r.headers, r.body);
        r.json()
    };
    assert_eq!(list()["hosts"], json!([]));

    answer_the_first_update(&fake);
    fake.sign_in_to(SERVICE, &c, &cookie);
    wait_until("the pull request", || {
        list()["pulls"].as_array().unwrap().len() == 1
    });
    let now = list();
    assert_eq!(now["hosts"][0]["problem"], Value::Null, "{now}");
    let pull = &now["pulls"][0];
    assert_eq!(pull["key"], "bitbucket:acme/web-app:419");
    assert_eq!(
        (&pull["head"], &pull["build"], &pull["merge"]),
        (&json!("5842fd26aaaa"), &json!("passed"), &json!("yes"))
    );

    let account = first_account(&c, &cookie, SERVICE);
    let path = format!("/api/services/accounts/{account}/sign-in");
    let r = browser(&c, &cookie, "DELETE", &path, None);
    assert_eq!(r.status, 204, "{}", r.body);
    let nothing = json!({ "updating": false, "hosts": [], "pulls": [] });
    wait_until("the list to go", || list() == nothing);

    let mut events = try_connect(&c, "since=0", &[("Cookie", &cookie)]).unwrap();
    let count = next(&mut events)["data"]["seq"].as_u64().unwrap();
    let mut changes = 0;
    for _ in 0..count {
        let event = next(&mut events);
        changes += usize::from(event["type"] == "pulls.changed");
        said += &event.to_string();
    }
    assert!(changes >= 2, "{said}");
    said += &std::fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default();
    let secrets = fake.secrets();
    assert!(!secrets.is_empty());
    assert!(secrets.iter().all(|secret| !said.contains(secret)));
}
