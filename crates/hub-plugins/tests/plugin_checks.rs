#![cfg(feature = "testing")]

mod common;

use std::time::Duration;

use common::machines::{browser, eventually};
use common::plugins::{
    CHECK, JOBS, NotedGit, Repo, SKILL, VIA, add, assert_error, core_with_agents_and, offering,
};
use common::{JSON, TestCore, sign_in};
use serde_json::{Value, json};

fn market(c: &TestCore, plugins: &[&str]) -> Repo {
    let path = |name: &&str| format!("{name}/skills/a/SKILL.md");
    let files: Vec<String> = plugins.iter().map(path).collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (path.as_str(), SKILL)).collect();
    Repo::market(c, "qa", &offering("qa", plugins), &files)
}

const DAY: i64 = 24 * 60 * 60;

fn later(c: &TestCore, secs: i64) -> String {
    c.clock.advance(secs);
    sign_in(c)
}

fn checks(c: &TestCore, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", JOBS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["checks"].clone()
}

fn when_checked(c: &TestCore, cookie: &str) -> Value {
    let mut now = Value::Null;
    eventually(Duration::from_secs(30), "the checks to end", || {
        now = checks(c, cookie);
        let mut all = now.as_array().unwrap().iter();
        all.all(|check| check["checking"] == false)
    });
    now
}

fn noted() -> (TestCore, String, NotedGit) {
    let mut git = None;
    let (c, cookie, _, _) = core_with_agents_and(&["claude"], |c| {
        let noted = NotedGit::new(c);
        c.hooks_mut().git = Some(noted.path.clone());
        git = Some(noted);
    });
    (c, cookie, git.unwrap())
}

#[test]
fn refused_checks_start_nothing() {
    let (c, cookie, git) = noted();
    add(&c, &cookie, &market(&c, &["jira"]).url());
    let cookie = later(&c, DAY + 1);
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let runs = git.runs();
    let bearer = c.bearer();
    let token = ("Authorization", bearer.as_str());
    let send = |auth: &[(&str, &str)]| {
        let mut headers = auth.to_vec();
        headers.push(JSON);
        c.req("POST", CHECK, &headers, Some("{}"))
    };
    assert_error(&send(&[]), 401, "UNAUTHORIZED");
    assert_error(&send(&[token]), 403, "BROWSER_ONLY");
    assert_error(&send(&[("Cookie", &locked)]), 423, "LOCKED");
    for body in ["[]", "x", "1"] {
        let r = browser(&c, &cookie, "POST", CHECK, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert_eq!(checks(&c, &cookie), json!([]));
    assert_eq!(git.runs(), runs);

    assert_eq!(send(&[token, VIA]).status, 202);
    assert_eq!(when_checked(&c, &cookie), json!([]));
    assert_eq!(git.downloads("qa"), 2);
}
