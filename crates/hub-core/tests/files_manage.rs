//! `/api/files/*` routes that change files (PRD-38) over real HTTP, against a temporary home
//! folder: what Hub keeps from being changed, creating folders, renaming, and downloading
//! several items as one zip.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

/// Every byte but letters and digits percent-encoded, for a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    c.req(
        "POST",
        path,
        &[("Cookie", cookie), JSON],
        Some(&body.to_string()),
    )
}

fn mkdir(c: &TestCore, cookie: &str, dir: &Path, name: &str) -> Resp {
    post(
        c,
        cookie,
        "/api/files/mkdir",
        &json!({"path": dir.to_string_lossy(), "name": name}),
    )
}

fn rename(c: &TestCore, cookie: &str, path: &Path, name: &str) -> Resp {
    post(
        c,
        cookie,
        "/api/files/rename",
        &json!({"path": path.to_string_lossy(), "name": name}),
    )
}

/// `path` as the core spells it.
fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

fn list(c: &TestCore, cookie: &str, path: &Path) -> Value {
    let url = format!("/api/files/list?path={}", encode(&path.to_string_lossy()));
    let r = c.req("GET", &url, &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn entry<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {body}"))
}

#[test]
fn a_listing_says_what_hub_keeps() {
    let (c, cookie) = core();
    let tmp = c.dir.path();
    fs::write(tmp.join("loose.txt"), b"x").unwrap();

    let top = list(&c, &cookie, tmp);
    assert_eq!(top["lock"], Value::Null);
    // `<tmp>` holds the data folder, so it is above it.
    assert_eq!(top["selfLock"], "hub");
    assert_eq!(entry(&top, "data")["lock"], "hub");
    assert_eq!(entry(&top, "data")["inside"], true);
    assert_eq!(entry(&top, "home")["lock"], "root");
    assert_eq!(entry(&top, "home")["inside"], false);
    assert_eq!(entry(&top, "web")["lock"], Value::Null);
    assert_eq!(entry(&top, "web")["inside"], false);
    let file = entry(&top, "loose.txt");
    assert_eq!(file["lock"], Value::Null);
    assert!(file.get("inside").is_none(), "{file}");

    let data = list(&c, &cookie, &c.data_dir());
    assert_eq!(data["lock"], "inside");
    assert_eq!(data["selfLock"], "hub");
    let entries = data["entries"].as_array().unwrap();
    assert!(!entries.is_empty());
    for e in entries {
        assert_eq!(e["lock"], "hub", "{e}");
    }

    let home = list(&c, &cookie, &c.home());
    assert_eq!(home["lock"], Value::Null);
    assert_eq!(home["selfLock"], "root");
}

#[test]
fn a_listing_knows_the_trash_folders() {
    let (c, cookie) = core();
    let trash = c.home().join(".alweice-trash-x");
    fs::create_dir_all(&trash).unwrap();
    c.db()
        .execute(
            "INSERT INTO trash_roots (root) VALUES (?1)",
            [trash.to_string_lossy()],
        )
        .unwrap();

    let home = list(&c, &cookie, &c.home());
    assert_eq!(entry(&home, ".alweice-trash-x")["lock"], "trash");
    assert_eq!(entry(&home, ".alweice-trash-x")["inside"], true);
    let inside = list(&c, &cookie, &trash);
    assert_eq!(inside["lock"], "inside");
    assert_eq!(inside["selfLock"], "trash");
}

#[test]
fn folder_browsing_does_not_show_locks() {
    let (c, _) = core();
    fs::create_dir_all(c.home().join("work")).unwrap();
    let url = format!("/api/dirs?path={}", encode(&c.home().to_string_lossy()));
    let r = c.req("GET", &url, &[("Authorization", &c.bearer())], None);
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    let mut keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["dirs", "parent", "path", "roots"]);
    assert_eq!(body["dirs"], json!(["work"]));
}

#[test]
fn mkdir_makes_a_folder() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let r = mkdir(&c, &cookie, &proj, "notes");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"path": normalized(&c, &proj.join("notes"))})
    );
    assert!(proj.join("notes").is_dir());
    // The home folder and a folder above the data folder take new folders.
    assert_eq!(mkdir(&c, &cookie, &c.home(), "top").status, 200);
    assert_eq!(mkdir(&c, &cookie, c.dir.path(), "beside").status, 200);
}

#[test]
fn mkdir_errors() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("file.txt"), b"x").unwrap();
    assert_error(&mkdir(&c, &cookie, &proj, ""), 400, "NAME_EMPTY");
    let r = mkdir(&c, &cookie, &proj, "a/b");
    assert_error(&r, 400, "NAME_INVALID");
    assert!(
        r.json()["error"]["message"].as_str().unwrap().contains('/'),
        "{}",
        r.body
    );
    let r = mkdir(&c, &cookie, &proj, "..");
    assert_error(&r, 400, "NAME_INVALID");
    assert_eq!(r.json()["error"]["message"], "Names can't be . or ..");

    assert_eq!(mkdir(&c, &cookie, &proj, "notes").status, 200);
    let r = mkdir(&c, &cookie, &proj, "notes");
    assert_error(&r, 409, "NAME_TAKEN");
    assert_eq!(
        r.json()["error"]["message"],
        "An item named notes already exists here."
    );
    assert_error(&mkdir(&c, &cookie, &proj, "file.txt"), 409, "NAME_TAKEN");

    let r = mkdir(&c, &cookie, &c.data_dir(), "x");
    assert_error(&r, 403, "PATH_LOCKED");
    assert_eq!(r.json()["error"]["message"], "Hub needs this folder.");
    assert!(!c.data_dir().join("x").exists());

    assert_error(
        &mkdir(&c, &cookie, &proj.join("missing"), "x"),
        404,
        "DIR_NOT_FOUND",
    );
    assert_error(
        &mkdir(&c, &cookie, &proj.join("file.txt"), "x"),
        400,
        "NOT_A_DIR",
    );
    let r = post(
        &c,
        &cookie,
        "/api/files/mkdir",
        &json!({"path": "relative", "name": "x"}),
    );
    assert_error(&r, 400, "DIR_NOT_ABSOLUTE");
    let r = post(
        &c,
        &cookie,
        "/api/files/mkdir",
        &json!({"path": proj.to_string_lossy()}),
    );
    assert_error(&r, 400, "BAD_REQUEST");
}

#[test]
fn mkdir_in_the_trash_says_so() {
    let (c, cookie) = core();
    let trash = c.home().join(".alweice-trash-x");
    fs::create_dir_all(&trash).unwrap();
    c.db()
        .execute(
            "INSERT INTO trash_roots (root) VALUES (?1)",
            [trash.to_string_lossy()],
        )
        .unwrap();
    let r = mkdir(&c, &cookie, &trash, "x");
    assert_error(&r, 403, "PATH_LOCKED");
    assert_eq!(
        r.json()["error"]["message"],
        "Use Recently deleted to manage the trash."
    );
}

#[cfg(windows)]
#[test]
fn mkdir_refuses_windows_names() {
    let (c, cookie) = core();
    let home = c.home();
    let r = mkdir(&c, &cookie, &home, "CON");
    assert_error(&r, 400, "NAME_RESERVED");
    assert_eq!(r.json()["error"]["message"], "CON is reserved by Windows.");
    assert_error(&mkdir(&c, &cookie, &home, "a."), 400, "NAME_TRAILING");
    assert_error(&mkdir(&c, &cookie, &home, "a:b"), 400, "NAME_INVALID");
}

#[cfg(unix)]
#[test]
fn mkdir_in_a_read_only_folder_is_permission_denied() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let ro = c.home().join("ro");
    fs::create_dir_all(&ro).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let r = mkdir(&c, &cookie, &ro, "x");
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
    assert_error(&r, 400, "PERMISSION_DENIED");
}

#[test]
fn rename_renames_files_and_folders() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(proj.join("old")).unwrap();
    fs::write(proj.join("old/in.txt"), b"in").unwrap();
    fs::write(proj.join("draft.md"), b"text").unwrap();

    let r = rename(&c, &cookie, &proj.join("draft.md"), "final.md");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"path": normalized(&c, &proj.join("final.md"))})
    );
    assert_eq!(fs::read(proj.join("final.md")).unwrap(), b"text");
    assert!(!proj.join("draft.md").exists());

    let r = rename(&c, &cookie, &proj.join("old"), "new");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(proj.join("new/in.txt")).unwrap(), b"in");
    assert!(!proj.join("old").exists());

    // The same name again changes nothing.
    let r = rename(&c, &cookie, &proj.join("new"), "new");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &proj.join("new"))}));
    assert_eq!(names_in(&proj), ["final.md", "new"]);
}

#[cfg(unix)]
#[test]
fn rename_renames_a_link_not_its_target() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(proj.join("target")).unwrap();
    std::os::unix::fs::symlink(proj.join("target"), proj.join("link")).unwrap();
    let r = rename(&c, &cookie, &proj.join("link"), "renamed");
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        fs::symlink_metadata(proj.join("renamed"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(names_in(&proj), ["renamed", "target"]);
}

#[test]
fn rename_errors() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("a.txt"), b"a").unwrap();
    fs::write(proj.join("b.txt"), b"b").unwrap();

    assert_error(
        &rename(&c, &cookie, &proj.join("a.txt"), "b.txt"),
        409,
        "NAME_TAKEN",
    );
    assert_eq!(fs::read(proj.join("a.txt")).unwrap(), b"a");
    assert_eq!(fs::read(proj.join("b.txt")).unwrap(), b"b");

    assert_error(
        &rename(&c, &cookie, &proj.join("a.txt"), ""),
        400,
        "NAME_EMPTY",
    );
    let r = rename(&c, &cookie, &proj.join("a.txt"), "x/y");
    assert_error(&r, 400, "NAME_INVALID");
    assert!(
        r.json()["error"]["message"].as_str().unwrap().contains('/'),
        "{}",
        r.body
    );
    assert_error(
        &rename(&c, &cookie, &proj.join("gone.txt"), "x"),
        404,
        "ITEM_GONE",
    );

    let r = rename(&c, &cookie, &c.home(), "elsewhere");
    assert_error(&r, 403, "PATH_LOCKED");
    assert_eq!(
        r.json()["error"]["message"],
        "Drives and your home folder can't be changed."
    );
    let db = fs::read_dir(c.data_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_file())
        .unwrap();
    let r = rename(&c, &cookie, &db, "moved");
    assert_error(&r, 403, "PATH_LOCKED");
    assert_eq!(r.json()["error"]["message"], "Hub needs this folder.");
    assert!(db.exists());
    assert_error(&rename(&c, &cookie, c.dir.path(), "x"), 403, "PATH_LOCKED");
    assert_eq!(names_in(&proj), ["a.txt", "b.txt"]);
}

#[cfg(windows)]
#[test]
fn rename_changes_only_the_case() {
    let (c, cookie) = core();
    let proj = c.home().join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("readme.md"), b"text").unwrap();
    let r = rename(&c, &cookie, &proj.join("readme.md"), "README.md");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(names_in(&proj), ["README.md"]);
    assert_eq!(fs::read(proj.join("README.md")).unwrap(), b"text");
}

/// The routes that change files, each with a body that would work.
fn changes(c: &TestCore) -> [(&'static str, Value); 2] {
    let home = c.home();
    [
        (
            "mkdir",
            json!({"path": home.to_string_lossy(), "name": "made"}),
        ),
        (
            "rename",
            json!({"path": home.join("a.txt").to_string_lossy(), "name": "b.txt"}),
        ),
    ]
}

#[test]
fn changes_take_a_browser() {
    let (c, _) = core();
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let bearer = c.bearer();
    for (route, body) in changes(&c) {
        let path = format!("/api/files/{route}");
        let body = body.to_string();
        let r = c.req(
            "POST",
            &path,
            &[("Authorization", &bearer), JSON],
            Some(&body),
        );
        assert_error(&r, 403, "BROWSER_ONLY");
        let r = c.req("POST", &path, &[JSON], Some(&body));
        assert_eq!(r.status, 401, "{route}: {}", r.body);
    }
    assert_eq!(names_in(&c.home()), ["a.txt"]);
}

#[test]
fn a_locked_browser_changes_nothing() {
    let (c, cookie) = core();
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (route, body) in changes(&c) {
        let r = post(&c, &cookie, &format!("/api/files/{route}"), &body);
        assert_error(&r, 423, "LOCKED");
    }
    assert_eq!(names_in(&c.home()), ["a.txt"]);
}

#[test]
fn a_browser_changes_another_cores_files() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    fs::write(b.home().join("a.txt"), b"a").unwrap();
    connect_to(&a, "m1", &b);
    for (route, body) in changes(&b) {
        let r = post(
            &a,
            &cookie,
            &format!("/api/machines/m1/api/files/{route}"),
            &body,
        );
        assert_eq!(r.status, 200, "{route}: {}", r.body);
    }
    assert_eq!(names_in(&b.home()), ["b.txt", "made"]);
}

#[test]
fn this_cores_token_never_changes_a_remote_machines_files() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (route, body) in changes(&a) {
        let path = format!("/api/machines/m1/api/files/{route}");
        let body = body.to_string();
        for auth in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), VIA, JSON],
        ] {
            let r = a.req("POST", &path, &auth, Some(&body));
            assert_error(&r, 403, "BROWSER_ONLY");
        }
        assert!(
            remote.seen_at(&format!("/api/files/{route}")).is_empty(),
            "{route}"
        );
    }
}
