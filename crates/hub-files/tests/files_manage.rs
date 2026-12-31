#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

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
