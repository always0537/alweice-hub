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

fn batch(c: &TestCore, cookie: &str, prefix: &str, body: &Value) -> Resp {
    post(
        c,
        cookie,
        &format!("{prefix}/api/files/download/batch"),
        body,
    )
}

fn code_for(c: &TestCore, cookie: &str, paths: &[String]) -> String {
    let r = batch(c, cookie, "", &json!({ "paths": paths }));
    assert_eq!(r.status, 200, "{}", r.body);
    let code = r.json()["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 32);
    code
}

fn fetch(c: &TestCore, cookie: &str, prefix: &str, code: &str) -> Resp {
    let url = format!("{prefix}/api/files/download?batch={code}");
    c.req("GET", &url, &[("Cookie", cookie)], None)
}

fn strings(paths: &[&Path]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn unzip(bytes: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if entry.is_dir() {
                (name, None)
            } else {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                (name, Some(bytes))
            }
        })
        .collect()
}

fn zip_names(r: &Resp) -> Vec<String> {
    unzip(&r.bytes).into_iter().map(|(n, _)| n).collect()
}

fn zipped(r: &Resp, name: &str) -> Option<Vec<u8>> {
    unzip(&r.bytes)
        .into_iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, b)| b)
}

/// `<home>/shots` with `a.png` and the folder `b` (`b/c.txt`, `b/d/e.txt`).
fn shots(c: &TestCore) -> std::path::PathBuf {
    let shots = c.home().join("shots");
    fs::create_dir_all(shots.join("b/d")).unwrap();
    fs::write(shots.join("a.png"), b"png").unwrap();
    fs::write(shots.join("b/c.txt"), b"c").unwrap();
    fs::write(shots.join("b/d/e.txt"), b"e").unwrap();
    shots
}

#[test]
fn several_items_download_as_one_zip() {
    let (c, cookie) = core();
    let shots = shots(&c);
    let code = code_for(
        &c,
        &cookie,
        &strings(&[&shots.join("a.png"), &shots.join("b")]),
    );
    let r = fetch(&c, &cookie, "", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/zip"));
    assert_eq!(
        r.header("content-disposition"),
        Some("attachment; filename*=UTF-8''shots.zip")
    );
    assert_eq!(
        zip_names(&r),
        ["a.png", "b/", "b/c.txt", "b/d/", "b/d/e.txt"]
    );
    assert_eq!(zipped(&r, "a.png"), Some(b"png".to_vec()));
    assert_eq!(zipped(&r, "b/d/e.txt"), Some(b"e".to_vec()));
}

#[test]
fn items_from_different_folders_make_files_zip() {
    let (c, cookie) = core();
    let home = c.home();
    fs::create_dir_all(home.join("x")).unwrap();
    fs::create_dir_all(home.join("y")).unwrap();
    fs::write(home.join("x/a.txt"), b"x").unwrap();
    fs::write(home.join("y/a.txt"), b"y").unwrap();
    let code = code_for(
        &c,
        &cookie,
        &strings(&[&home.join("x/a.txt"), &home.join("y/a.txt")]),
    );
    let r = fetch(&c, &cookie, "", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.header("content-disposition"),
        Some("attachment; filename*=UTF-8''files.zip")
    );
    assert_eq!(zip_names(&r), ["a.txt", "a (2).txt"]);
    assert_eq!(zipped(&r, "a (2).txt"), Some(b"y".to_vec()));
}

#[test]
fn a_code_is_used_once_within_a_minute_by_its_sign_in() {
    let (mut c, cookie) = core();
    let shots = shots(&c);
    let one = strings(&[&shots.join("a.png")]);

    let code = code_for(&c, &cookie, &one);
    assert_eq!(fetch(&c, &cookie, "", &code).status, 200);
    assert_error(&fetch(&c, &cookie, "", &code), 404, "BATCH_GONE");

    let code = code_for(&c, &cookie, &one);
    c.clock.advance(61);
    let r = fetch(&c, &cookie, "", &code);
    assert_error(&r, 404, "BATCH_GONE");
    assert_eq!(
        r.json()["error"]["message"],
        "That download link has expired."
    );

    let other = sign_in(&c);
    assert_ne!(other, cookie);
    let code = code_for(&c, &cookie, &one);
    assert_error(&fetch(&c, &other, "", &code), 404, "BATCH_GONE");
    let r = fetch(&c, &cookie, "", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(zip_names(&r), ["a.png"]);

    let code = code_for(&c, &cookie, &one);
    c.restart();
    let cookie = sign_in(&c);
    assert_error(&fetch(&c, &cookie, "", &code), 404, "BATCH_GONE");
}

#[test]
fn what_a_batch_takes() {
    let (c, cookie) = core();
    let shots = shots(&c);
    let too_many: Vec<String> = (0..=1000).map(|i| format!("~/f{i}")).collect();
    let r = batch(&c, &cookie, "", &json!({ "paths": too_many }));
    assert_error(&r, 400, "BAD_REQUEST");
    assert_error(
        &batch(&c, &cookie, "", &json!({ "paths": [] })),
        400,
        "BAD_REQUEST",
    );
    assert_error(
        &batch(&c, &cookie, "", &json!({ "paths": ["rel/a"] })),
        400,
        "DIR_NOT_ABSOLUTE",
    );
    assert_error(
        &batch(&c, &cookie, "", &json!({ "paths": [1] })),
        400,
        "BAD_REQUEST",
    );
    assert_error(&batch(&c, &cookie, "", &json!({})), 400, "BAD_REQUEST");
    let r = batch(&c, &cookie, "", &json!({ "code": 7, "paths": ["~/a"] }));
    assert_error(&r, 400, "BAD_REQUEST");

    let code = code_for(&c, &cookie, &strings(&[&shots.join("a.png")]));
    let url = format!(
        "/api/files/download?batch={code}&path={}",
        encode(&shots.join("a.png").to_string_lossy())
    );
    let r = c.req("GET", &url, &[("Cookie", &cookie)], None);
    assert_error(&r, 400, "BAD_REQUEST");
}

#[test]
fn a_code_takes_paths_in_several_batches() {
    let (c, cookie) = core();
    let home = c.home();
    fs::create_dir_all(home.join("x")).unwrap();
    fs::create_dir_all(home.join("y")).unwrap();
    fs::write(home.join("x/a.txt"), b"a").unwrap();
    fs::write(home.join("y/b.txt"), b"b").unwrap();
    let mut first = vec![home.join("x/a.txt").to_string_lossy().into_owned()];
    first.extend((1..600).map(|i| format!("~/f{i}")));
    let mut second = vec![home.join("y/b.txt").to_string_lossy().into_owned()];
    second.extend((1..400).map(|i| format!("~/g{i}")));

    let code = code_for(&c, &cookie, &first);
    c.clock.advance(50);
    let r = batch(&c, &cookie, "", &json!({ "code": code, "paths": second }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["code"], code.as_str());
    let r = batch(&c, &cookie, "", &json!({ "code": code, "paths": ["~/h"] }));
    assert_error(&r, 400, "BAD_REQUEST");
    let other = sign_in(&c);
    let r = batch(&c, &other, "", &json!({ "code": code, "paths": ["~/h"] }));
    assert_error(&r, 404, "BATCH_GONE");
    c.clock.advance(50);

    let r = fetch(&c, &cookie, "", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    let names = zip_names(&r);
    assert!(names.contains(&"a.txt".to_string()) && names.contains(&"b.txt".to_string()));
    let skipped = String::from_utf8(zipped(&r, "_skipped.txt").unwrap()).unwrap();
    assert_eq!(skipped.lines().count(), 998);
    assert!(
        skipped.lines().all(|l| l.ends_with("\u{2014} missing")),
        "{skipped}"
    );

    let r = batch(&c, &cookie, "", &json!({ "code": code, "paths": ["~/h"] }));
    assert_error(&r, 404, "BATCH_GONE");
}

#[test]
fn an_item_gone_before_the_download_is_skipped() {
    let (c, cookie) = core();
    let shots = shots(&c);
    let code = code_for(
        &c,
        &cookie,
        &strings(&[&shots.join("a.png"), &shots.join("b")]),
    );
    fs::remove_file(shots.join("a.png")).unwrap();
    let r = fetch(&c, &cookie, "", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        zipped(&r, "_skipped.txt"),
        Some("a.png \u{2014} missing\n".as_bytes().to_vec())
    );
    assert_eq!(zipped(&r, "b/c.txt"), Some(b"c".to_vec()));
}

#[test]
fn a_batch_takes_a_browser() {
    let (c, _) = core();
    let body = json!({ "paths": ["~/a"] }).to_string();
    let r = c.req(
        "POST",
        "/api/files/download/batch",
        &[("Authorization", &c.bearer()), JSON],
        Some(&body),
    );
    assert_error(&r, 403, "BROWSER_ONLY");
}

#[test]
fn a_browser_downloads_several_items_of_another_core() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let shots = shots(&b);
    connect_to(&a, "m1", &b);
    let paths = strings(&[&shots.join("a.png"), &shots.join("b")]);
    let r = batch(&a, &cookie, "/api/machines/m1", &json!({ "paths": paths }));
    assert_eq!(r.status, 200, "{}", r.body);
    let code = r.json()["code"].as_str().unwrap().to_string();
    let r = fetch(&a, &cookie, "/api/machines/m1", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        zip_names(&r),
        ["a.png", "b/", "b/c.txt", "b/d/", "b/d/e.txt"]
    );
}
