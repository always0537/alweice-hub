#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::json;

#[test]
fn only_for_a_browser() {
    let w = world();
    let repo = w.repo("r");
    let folder = json!({ "folder": repo }).to_string();
    let routes = [
        ("GET", changes_path(&repo), None),
        ("GET", diff_path(&repo, "uncommitted", "a", None), None),
        ("POST", FETCH.to_string(), Some(&*folder)),
    ];
    for (method, path, body) in routes {
        let r = w.core.req(method, &path, &[JSON], body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let r = with_token(&w.core, method, &path, body);
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);

        let bearer = w.core.bearer();
        let from_a_hub = [
            ("Authorization", bearer.as_str()),
            ("X-Alweice-Via", "browser"),
            JSON,
        ];
        let r = w.core.req(method, &path, &from_a_hub, body);
        assert_eq!(r.status, 200, "{path}: {}", r.body);
        let r = browser(&w.core, &w.cookie, method, &path, body);
        assert_eq!(r.status, 200, "{path}: {}", r.body);

        let r = browser(&w.core, &w.cookie, "POST", "/api/lock", Some("{}"));
        assert_eq!(r.status, 204, "{}", r.body);
        let r = browser(&w.core, &w.cookie, method, &path, body);
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
        let password = json!({ "password": PASSWORD }).to_string();
        let r = browser(&w.core, &w.cookie, "POST", "/api/unlock", Some(&password));
        assert_eq!(r.status, 204, "{}", r.body);
    }
}

#[test]
fn only_followed_folders() {
    let w = world();
    let repo = w.repo("above/r");
    let other = w.at("other");
    init(&other);
    for folder in [&*other, repo.parent().unwrap(), &w.at("none"), "r".as_ref()] {
        for path in [
            changes_path(folder),
            diff_path(folder, "uncommitted", "a", None),
        ] {
            let r = w.get(&path);
            assert_eq!(r.status, 404, "{path}: {}", r.body);
            assert_eq!(r.code(), "FOLDER_NOT_FOLLOWED");
        }
        let r = w.post_fetch(folder);
        assert_eq!((r.status, &*r.code()), (404, "FOLDER_NOT_FOLLOWED"));
    }
    let root = encoded(s(&repo));
    for path in [
        "/api/git/changes".to_string(),
        "/api/git/diff?group=uncommitted&path=a".to_string(),
        format!("/api/git/diff?root={root}&path=a"),
        format!("/api/git/diff?root={root}&group=uncommitted"),
    ] {
        assert_error(&w.get(&path), 400, "BAD_REQUEST", "Bad query.");
    }
    let r = browser(&w.core, &w.cookie, "POST", FETCH, Some("{}"));
    assert_error(&r, 400, "BAD_REQUEST", "\"folder\" must be a string.");
}

#[test]
fn the_root_is_found_through_a_folder_in_it() {
    let w = world();
    let repo = w.at("r");
    init(&repo);
    write(&repo, "sub/a.txt", "1\n");
    w.follow(&repo.join("sub"));
    let diff = w.diff(&repo, "uncommitted", "sub/a.txt", None);
    assert_eq!(changed_rows(&diff), ["add 1"]);
}
