#![cfg(feature = "testing")]

mod common;

use common::*;

const ROUTES: &[(&str, &str, Option<&str>)] = &[("GET", "/api/git/changes", None)];

#[test]
fn only_for_a_browser() {
    let w = world();
    let repo = w.repo("r");
    let folder = encoded(s(&repo));
    for (method, path, body) in ROUTES {
        let path = format!("{path}?folder={folder}");
        let r = w.core.req(method, &path, &[], *body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let r = with_token(&w.core, method, &path, *body);
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);

        let bearer = w.core.bearer();
        let from_a_hub = [
            ("Authorization", bearer.as_str()),
            ("X-Alweice-Via", "browser"),
            JSON,
        ];
        let r = w.core.req(method, &path, &from_a_hub, *body);
        assert_eq!(r.status, 200, "{path}: {}", r.body);
        let r = browser(&w.core, &w.cookie, method, &path, *body);
        assert_eq!(r.status, 200, "{path}: {}", r.body);

        let r = browser(&w.core, &w.cookie, "POST", "/api/lock", Some("{}"));
        assert_eq!(r.status, 204, "{}", r.body);
        let r = browser(&w.core, &w.cookie, method, &path, *body);
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
        let password = serde_json::json!({ "password": PASSWORD }).to_string();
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
        let r = w.get(&changes_path(folder));
        assert_eq!(r.status, 404, "{}: {}", folder.display(), r.body);
        assert_eq!(r.code(), "FOLDER_NOT_FOLLOWED");
    }
    let r = w.get("/api/git/changes");
    assert_error(&r, 400, "BAD_REQUEST", "Bad query.");
}
