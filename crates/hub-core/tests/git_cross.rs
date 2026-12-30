#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::machines::{browser, connect_route, connect_to, route_to};
use common::messages::{Hub, code, hub};
use common::remote::ok_remote;
use hub_folders::testing::{as_git_spells, changes_path, diff_path, repo};
use serde_json::json;

fn session_in_a_repo_with(hub: &Hub, text: &str) -> PathBuf {
    let folder = as_git_spells(hub.c.dir.path()).join("repo");
    repo(&folder);
    fs::write(folder.join("a.txt"), text).unwrap();
    hub.start_in(&hub.agent, folder.to_str().unwrap(), "x");
    folder
}

#[test]
fn another_machines_folder() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "b", &b.c);
    let here = session_in_a_repo_with(&a, "here\n");
    let there = session_in_a_repo_with(&b, "one\ntwo\n");
    let changes = format!("/api/machines/b{}", changes_path(&there));
    let diff = diff_path(&there, "uncommitted", "a.txt", None);
    let diff = format!("/api/machines/b{diff}");

    let ask = |path: &str| browser(&a.c, &a.cookie, "GET", path, None);
    let r = ask(&changes);
    assert_eq!(r.status, 200, "{}", r.body);
    let file = &r.json()["uncommitted"]["files"][0];
    assert_eq!(
        (&file["path"], &file["added"]),
        (&json!("a.txt"), &json!(2))
    );
    let r = ask(&diff);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["rows"][1]["text"], "one");
    let r = ask(&format!("/api/machines/b{}", changes_path(&here)));
    assert_eq!(code(&r), (404, "FOLDER_NOT_FOLLOWED".to_string()));

    let fake = ok_remote(&a.c);
    connect_route(&a.c, "fake", route_to(fake.port, &fake.token));
    let bearer = a.c.bearer();
    for path in [changes, diff] {
        let path = path.replacen("/b/", "/fake/", 1);
        let r = a.c.req("GET", &path, &[("Authorization", &bearer)], None);
        assert_eq!(code(&r), (403, "BROWSER_ONLY".to_string()));
    }
    let seen = fake.seen();
    assert!(!seen.iter().any(|seen| seen.path.starts_with("/api/git")));
}
