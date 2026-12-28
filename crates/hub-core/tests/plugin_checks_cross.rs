//! Checking for newer versions of plugins (PRD-55) on another machine. The other tests of the
//! checks are in hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::machines::{browser, connect_to, eventually, with_token};
use common::plugins::{JOBS, NotedGit, Repo, SKILL, add, assert_error, core_with_agents_and};
use common::{TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

/// A marketplace called `qa` offering each of `plugins` from the folder of its name.
fn offering(plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

/// `rel` in the plugin `name`, as [`offering`] has it.
fn at(name: &str, rel: &str) -> String {
    format!("{name}/{rel}")
}

/// The marketplace `qa` with these plugins, each with one skill.
fn market(c: &TestCore, plugins: &[&str]) -> Repo {
    let files: Vec<String> = plugins
        .iter()
        .map(|name| at(name, "skills/a/SKILL.md"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (path.as_str(), SKILL)).collect();
    Repo::market(c, "qa", &offering(plugins), &files)
}

const DAY: i64 = 24 * 60 * 60;

/// Moves the clock; the cookie of a browser signed in then, as the one before is locked.
fn later(c: &TestCore, secs: i64) -> String {
    c.clock.advance(secs);
    sign_in(c)
}

fn checks(c: &TestCore, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["checks"].clone()
}

/// Waits until nothing is checked any more; what could not be.
fn when_checked(c: &TestCore, cookie: &str) -> Value {
    let mut now = Value::Null;
    eventually(Duration::from_secs(30), "the checks to end", || {
        now = checks(c, cookie);
        let mut all = now.as_array().unwrap().iter();
        all.all(|check| check["checking"] == false)
    });
    now
}

/// A core with one agent and a [`NotedGit`].
fn noted() -> (TestCore, String, NotedGit) {
    let mut git = None;
    let (c, cookie, _, _) = core_with_agents_and(&["claude"], |c| {
        let noted = NotedGit::new(c);
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    (c, cookie, git.unwrap())
}

#[test]
fn on_another_machine() {
    let (a, cookie, on_a) = noted();
    let (b, b_cookie, on_b) = noted();
    let repo = market(&b, &["jira"]);
    add(&a, &cookie, &repo.url());
    add(&b, &b_cookie, &repo.url());
    let (cookie, b_cookie) = (later(&a, DAY + 1), later(&b, DAY + 1));
    let bearer = a.bearer();
    let auth = [("Authorization", bearer.as_str())];
    let mut socket = try_connect(&a, "since=0&m=", &auth).unwrap();
    connect_to(&a, "m1", &b);
    while next(&mut socket)["type"] != "machine.resync" {}
    let runs = on_a.runs();

    let there = "/api/machines/m1/api/plugins/check";
    assert_error(
        &with_token(&a, "POST", there, Some("{}")),
        403,
        "BROWSER_ONLY",
    );
    assert_eq!(on_b.downloads("qa"), 1);
    let r = browser(&a, &cookie, "POST", there, Some("{}"));
    assert_eq!((r.status, r.body.as_str()), (202, ""));
    assert_eq!(when_checked(&b, &b_cookie), json!([]));
    assert_eq!(on_b.downloads("qa"), 2);
    assert_eq!(on_a.runs(), runs);
}
