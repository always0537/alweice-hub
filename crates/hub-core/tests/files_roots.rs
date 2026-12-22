//! `/api/files/roots` (PRD-43) over real HTTP, against a temporary home folder: the folders made
//! the file panel's root, and how the list follows a folder renamed in Hub.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

const ROOTS: &str = "/api/files/roots";
const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

/// Makes the folder `rel` in the home folder.
fn folder(c: &TestCore, rel: &str) -> PathBuf {
    let path = rel.split('/').fold(c.home(), |p, part| p.join(part));
    fs::create_dir_all(&path).unwrap();
    path
}

/// `path` as the core spells it.
fn text(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &str) -> Resp {
    c.req("POST", path, &[("Cookie", cookie), JSON], Some(body))
}

fn add_text(c: &TestCore, cookie: &str, path: &str) -> Resp {
    post(c, cookie, ROOTS, &json!({ "path": path }).to_string())
}

fn add(c: &TestCore, cookie: &str, path: &Path) {
    let r = add_text(c, cookie, &path.to_string_lossy());
    assert_eq!(r.status, 204, "{}", r.body);
}

fn paths_in(r: &Resp) -> Vec<String> {
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect()
}

fn roots(c: &TestCore, cookie: &str) -> Vec<String> {
    paths_in(&c.req("GET", ROOTS, &[("Cookie", cookie)], None))
}

/// What the core keeps, for one no browser can ask.
fn kept(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM file_roots", [], |r| r.get(0))
        .unwrap()
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

#[test]
fn an_empty_list() {
    let (c, cookie) = core();
    let r = c.req("GET", ROOTS, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "folders": [] }));
    assert_eq!(r.header("cache-control"), Some("no-store"));
}

#[test]
fn the_newest_comes_first_and_only_once() {
    let (c, cookie) = core();
    let (a, b) = (folder(&c, "a"), folder(&c, "b"));
    for path in [&a, &b, &a] {
        add(&c, &cookie, path);
    }
    let r = c.req("GET", ROOTS, &[("Cookie", &cookie)], None);
    assert_eq!(
        r.json(),
        json!({ "folders": [{ "path": text(&c, &a) }, { "path": text(&c, &b) }] })
    );

    let r = add_text(&c, &cookie, "~/b");
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(roots(&c, &cookie), [text(&c, &b), text(&c, &a)]);
    let trailing = format!("{}{}", a.to_string_lossy(), std::path::MAIN_SEPARATOR);
    assert_eq!(add_text(&c, &cookie, &trailing).status, 204);
    assert_eq!(roots(&c, &cookie), [text(&c, &a), text(&c, &b)]);
}

#[cfg(windows)]
#[test]
fn case_only_differences_are_one_folder() {
    let (c, cookie) = core();
    let a = folder(&c, "Docs");
    add(&c, &cookie, &a);
    let upper = text(&c, &a).to_uppercase();
    assert_eq!(add_text(&c, &cookie, &upper).status, 204);
    assert_eq!(roots(&c, &cookie), [upper]);
}

#[cfg(unix)]
#[test]
fn case_tells_folders_apart() {
    let (c, cookie) = core();
    let (upper, lower) = (folder(&c, "Docs"), folder(&c, "docs"));
    add(&c, &cookie, &upper);
    add(&c, &cookie, &lower);
    assert_eq!(roots(&c, &cookie), [text(&c, &lower), text(&c, &upper)]);
}

#[test]
fn the_home_folder_is_not_kept() {
    let (c, cookie) = core();
    assert_eq!(add_text(&c, &cookie, "~").status, 204);
    add(&c, &cookie, &c.home());
    assert!(roots(&c, &cookie).is_empty());
    let a = folder(&c, "a");
    add(&c, &cookie, &a);
    assert_eq!(roots(&c, &cookie), [text(&c, &a)]);
}

#[test]
fn what_cannot_be_opened_is_not_kept() {
    let (c, cookie) = core();
    fs::write(c.home().join("file.txt"), b"x").unwrap();
    assert_error(&add_text(&c, &cookie, "relative"), 400, "DIR_NOT_ABSOLUTE");
    assert_error(&add_text(&c, &cookie, "~/missing"), 404, "DIR_NOT_FOUND");
    assert_error(&add_text(&c, &cookie, "~/file.txt"), 400, "NOT_A_DIR");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shut = folder(&c, "shut");
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads it all the same.
        let readable = fs::read_dir(&shut).is_ok();
        let r = (!readable).then(|| add_text(&c, &cookie, "~/shut"));
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
        if let Some(r) = r {
            assert_error(&r, 400, "DIR_UNREADABLE");
        }
    }
    assert!(roots(&c, &cookie).is_empty());
}

#[test]
fn a_bad_body() {
    let (c, cookie) = core();
    for body in ["not json", "[]", "{}", r#"{"path": 1}"#] {
        let mkdir = post(&c, &cookie, "/api/files/mkdir", body);
        let r = post(&c, &cookie, ROOTS, body);
        assert_error(&r, 400, &mkdir.code());
        assert_eq!(mkdir.status, 400, "{}", mkdir.body);
    }
    assert!(roots(&c, &cookie).is_empty());
}

#[test]
fn the_list_takes_a_browser() {
    let (c, cookie) = core();
    let body = json!({ "path": folder(&c, "a").to_string_lossy() }).to_string();
    let bearer = c.bearer();
    let both = |headers: &[(&str, &str)]| {
        [
            c.req("GET", ROOTS, headers, None),
            c.req("POST", ROOTS, &[headers, &[JSON]].concat(), Some(&body)),
        ]
    };
    for r in both(&[("Authorization", &bearer)]) {
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    for r in both(&[]) {
        assert_eq!(r.status, 401, "{}", r.body);
    }
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for r in both(&[("Cookie", &cookie)]) {
        assert_error(&r, 423, "LOCKED");
    }
    assert_eq!(kept(&c), 0);
}

#[test]
fn another_machines_list() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let there = folder(&b, "there");
    let forwarded = format!("/api/machines/m1{ROOTS}");
    let body = json!({ "path": there.to_string_lossy() }).to_string();
    let r = post(&a, &cookie, &forwarded, &body);
    assert_eq!(r.status, 204, "{}", r.body);
    let r = a.req("GET", &forwarded, &[("Cookie", &cookie)], None);
    assert_eq!(paths_in(&r), [text(&b, &there)]);
    assert_eq!((kept(&a), kept(&b)), (0, 1));

    let remote = ok_remote(&a);
    connect_route(&a, "m2", route_to(remote.port, &remote.token));
    let forwarded = format!("/api/machines/m2{ROOTS}");
    let bearer = a.bearer();
    for auth in [
        vec![("Authorization", bearer.as_str()), JSON],
        vec![("Authorization", bearer.as_str()), VIA, JSON],
    ] {
        assert_error(&a.req("GET", &forwarded, &auth, None), 403, "BROWSER_ONLY");
        assert_error(
            &a.req("POST", &forwarded, &auth, Some(&body)),
            403,
            "BROWSER_ONLY",
        );
    }
    assert!(remote.seen_at(ROOTS).is_empty());
}

#[test]
fn the_list_survives_a_restart() {
    let (mut c, cookie) = core();
    let (a, b) = (folder(&c, "a"), folder(&c, "b"));
    add(&c, &cookie, &a);
    add(&c, &cookie, &b);
    let expected = [text(&c, &b), text(&c, &a)];
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(roots(&c, &cookie), expected);
    fs::remove_dir(&b).unwrap();
    assert_eq!(roots(&c, &cookie), expected);
}

fn rename(c: &TestCore, cookie: &str, path: &Path, name: &str) {
    let body = json!({ "path": path.to_string_lossy(), "name": name }).to_string();
    let r = post(c, cookie, "/api/files/rename", &body);
    assert_eq!(r.status, 200, "{}", r.body);
}

/// The folders of `rels` in the home folder, as the core spells them.
fn texts(c: &TestCore, rels: &[&str]) -> Vec<String> {
    rels.iter()
        .map(|rel| {
            let path = rel.split('/').fold(c.home(), |p, part| p.join(part));
            text(c, &path)
        })
        .collect()
}

/// Makes the folders `rels` and puts them in the list, the first one the most recent.
fn listed(c: &TestCore, cookie: &str, rels: &[&str]) {
    for rel in rels.iter().rev() {
        add(c, cookie, &folder(c, rel));
    }
    assert_eq!(roots(c, cookie), texts(c, rels));
}

#[test]
fn a_rename_moves_the_list_along() {
    let (c, cookie) = core();
    listed(&c, &cookie, &["x/p/sub", "y", "x/pp", "x/p"]);
    rename(&c, &cookie, &c.home().join("x").join("p"), "q");
    assert_eq!(
        roots(&c, &cookie),
        texts(&c, &["x/q/sub", "y", "x/pp", "x/q"])
    );
}

#[test]
fn two_that_become_one_folder() {
    for order in [["x/new", "y", "x/old"], ["x/old", "y", "x/new"]] {
        let (c, cookie) = core();
        listed(&c, &cookie, &order);
        let x = c.home().join("x");
        fs::remove_dir(x.join("new")).unwrap();
        rename(&c, &cookie, &x.join("old"), "new");
        assert_eq!(roots(&c, &cookie), texts(&c, &["x/new", "y"]));
    }
}

#[test]
fn a_change_of_case_only() {
    let (c, cookie) = core();
    listed(&c, &cookie, &["x/Docs/sub", "y", "x/Docs"]);
    rename(&c, &cookie, &c.home().join("x").join("Docs"), "docs");
    assert_eq!(
        roots(&c, &cookie),
        texts(&c, &["x/docs/sub", "y", "x/docs"])
    );
}

#[cfg(unix)]
#[test]
fn a_change_of_case_leaves_the_other_folder() {
    let (c, cookie) = core();
    listed(&c, &cookie, &["x/DOCS", "x/Docs"]);
    rename(&c, &cookie, &c.home().join("x").join("Docs"), "docs");
    assert_eq!(roots(&c, &cookie), texts(&c, &["x/DOCS", "x/docs"]));
}

#[test]
fn a_rename_succeeds_without_the_list() {
    let (c, cookie) = core();
    let old = folder(&c, "old");
    let log = c.data_dir().join("logs").join("core.log");
    let errors = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(" ERROR "))
            .count()
    };
    c.db().execute("DROP TABLE file_roots", []).unwrap();
    let before = errors();
    rename(&c, &cookie, &old, "new");
    assert!(!old.exists() && c.home().join("new").is_dir());
    assert_eq!(errors(), before + 1);
}
