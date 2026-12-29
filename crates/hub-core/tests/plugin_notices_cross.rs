//! What the Hub tells of the plugins that update themselves (PRD-67): the `plugins.notice` event,
//! and the pushes to the devices. What there is to tell, and when, is tested in hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use common::TestCore;
use common::machines::browser;
use common::plugins::{
    INSTALLED, Repo, SKILL, add, core_with_agents_and, ended, events, refresh, sent, started,
};
use common::push::{PushService, topic, turned_on};
use common::quota::until;
use serde_json::{Value, json};

/// A core whose plugins update themselves, with `jira` 1 of the marketplace `qa` installed in its
/// only agent.
struct Hub {
    c: TestCore,
    cookie: String,
    repo: Repo,
    market: String,
}

impl Hub {
    fn new() -> Hub {
        let (c, cookie, _, _) = core_with_agents_and(&["claude"], |c| c.plugin_auto = Some(true));
        let offered = json!({ "name": "qa", "plugins": [{ "name": "jira", "source": "./jira" }] });
        let repo = Repo::market(&c, "qa", &offered, &[]);
        commit(&repo, 1);
        let market = add(&c, &cookie, &repo.url());
        let body = json!({ "marketplace": market, "plugin": "jira" }).to_string();
        let job = started(&browser(&c, &cookie, "POST", INSTALLED, Some(&body)));
        assert_eq!(ended(&c, &cookie, &job), None);
        Hub {
            c,
            cookie,
            repo,
            market,
        }
    }

    /// The marketplace has this version now, which the core then finds and updates to by itself.
    fn offer(&self, version: usize) {
        commit(&self.repo, version);
        started(&refresh(&self.c, &self.cookie, &self.market));
    }
}

fn commit(repo: &Repo, version: usize) {
    let manifest = json!({ "version": format!("{version}.0.0") }).to_string();
    repo.commit(&[
        ("jira/.claude-plugin/plugin.json", &manifest),
        ("jira/skills/a/SKILL.md", &format!("{SKILL}{version}")),
    ]);
}

/// The plugins of the notice that `jira` was updated to `version`.
fn updated_to(version: usize) -> Value {
    json!([{ "name": "jira", "version": format!("{version}.0.0"), "off": [] }])
}

fn is_notice(event: &Value) -> bool {
    event["type"] == "plugins.notice"
}

#[test]
fn an_update_is_pushed() {
    let hub = Hub::new();
    let service = PushService::start();
    let devices = ["a", "b"].map(|name| (name, turned_on(&hub.c, &service, name).1));
    let mut topics = Vec::new();
    // The two requests after the second update are of it: each device got the first one once.
    for version in [2, 3] {
        hub.offer(version);
        let mut got = [service.next(), service.next()];
        got.sort_by(|x, y| x.name.cmp(&y.name));
        for (got, (name, browser)) in got.iter().zip(&devices) {
            assert_eq!(got.name, *name);
            let said = got.payload(browser);
            let id = said["id"].as_str().unwrap();
            assert_eq!(
                said,
                json!({ "v": 1, "kind": "plugins", "id": id, "event": "updated",
                        "plugins": updated_to(version), "more": 0 })
            );
            let expected = topic(&format!("plugins-{id}"));
            assert_eq!(got.header("Topic"), Some(expected.as_str()));
            assert_eq!(got.header("TTL"), Some("86400"));
        }
        topics.push(got[0].header("Topic").unwrap().to_string());
    }
    assert_ne!(topics[0], topics[1]);
}

#[test]
fn an_update_is_an_event() {
    let hub = Hub::new();
    let mut socket = events(&hub.c);
    sent(&hub.c, &mut socket);
    hub.offer(2);
    let mut told = until(&mut socket, is_notice);
    let notice = told.pop().unwrap();
    assert_eq!(notice["machine"], "local");
    assert_eq!(notice["session"], Value::Null);
    let id = &notice["data"]["id"];
    assert!(id.is_string());
    assert_eq!(
        notice["data"],
        json!({ "id": id, "event": "updated", "plugins": updated_to(2) })
    );
    told.retain(|event| event["type"] == "plugins.changed");
    assert!(!told.is_empty());
    for event in told {
        assert!(!event["data"].to_string().contains("jira"), "{event}");
    }
}
