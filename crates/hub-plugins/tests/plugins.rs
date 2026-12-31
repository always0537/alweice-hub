#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::machines::browser;
use common::plugins::{
    MARKETPLACES, Repo, assert_error, core, core_with_waiting_git, ended, events, jobs, list,
    marketplaces, names_in, open, plugins_dir, post_marketplace, sent, started,
};
use common::{TestCore, files_under, sign_in};
use serde_json::{Value, json};

fn empty(name: &str) -> Value {
    json!({ "name": name, "plugins": [] })
}

fn assert_nowhere(c: &TestCore, events: &[Value], needle: &str) {
    for file in files_under(&c.data_dir()) {
        let bytes = fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle} in {}",
            file.display()
        );
    }
    let events = serde_json::to_string(events).unwrap();
    assert!(!events.contains(needle), "{needle} in an event");
}

#[test]
fn adds_a_marketplace() {
    let (c, cookie) = core_with_waiting_git(|_| {});
    let repo = Repo::market(&c, "qa", &empty("qa-agent-skills"), &[("a.txt", "a")]);
    let id = started(&post_marketplace(&c, &cookie, &repo.url()));
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "add_marketplace", "plugin": null, "marketplace": null,
            "agent": null, "project": null, "url": repo.url(), "state": "running",
            "step": "downloading",
            "error": null, "failures": [],
        })]
    );
    assert!(marketplaces(&c).is_empty());
    open(&c);
    assert_eq!(ended(&c, &cookie, &id), None);

    let added = marketplaces(&c);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["name"], "qa-agent-skills");
    assert_eq!(added[0]["url"], repo.url());
    assert_eq!(added[0]["refreshed"], common::START);
    let folder = plugins_dir(&c, "marketplaces").join(added[0]["id"].as_str().unwrap());
    assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "a");
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    assert_eq!(list(&c, &cookie)["marketplaces"][0]["id"], added[0]["id"]);
}

#[test]
fn addresses_that_are_refused() {
    let (mut c, cookie) = core();
    let mut socket = events(&c);
    for body in ["[]", "{}", r#"{"url":5}"#, "x"] {
        let r = browser(&c, &cookie, "POST", MARKETPLACES, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    for url in ["", "x", "http://host.example/r", "--upload-pack=x", "C:\\x"] {
        let r = post_marketplace(&c, &cookie, url);
        assert_error(&r, 400, "BAD_URL");
        assert_eq!(
            r.json()["error"]["message"],
            "Enter a Git address or a GitHub owner/repo."
        );
    }
    let secret = "hunter2-Kp93xT";
    let r = post_marketplace(&c, &cookie, &format!("https://me:{secret}@host.example/r"));
    assert_error(&r, 400, "URL_HAS_SECRET");
    assert!(!r.body.contains(secret));

    c.db()
        .execute(
            "INSERT INTO plugin_marketplaces
                 (id, name, url, url_key, commit_id, refreshed_at, added_at)
             VALUES ('01A', 'one', 'https://github.com/owner/repo.git',
                     'github.com/owner/repo', 'c1', 1, 1)",
            [],
        )
        .unwrap();
    for url in ["owner/repo", "git@github.com:owner/repo.git"] {
        assert_error(&post_marketplace(&c, &cookie, url), 409, "ALREADY_ADDED");
    }
    assert!(jobs(&c, &cookie).is_empty());
    let told = sent(&c, &mut socket);
    assert!(!told.iter().any(|e| e["type"] == "plugins.changed"));
    assert_nowhere(&c, &told, secret);

    c.hooks_mut().git = Some(PathBuf::new());
    c.restart();
    let cookie = sign_in(&c);
    let r = post_marketplace(&c, &cookie, "owner/other");
    assert_error(&r, 424, "GIT_NOT_FOUND");
    assert!(jobs(&c, &cookie).is_empty());
}
