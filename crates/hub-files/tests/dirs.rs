//! `GET /api/dirs` over real HTTP, against a temporary home folder.

#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::TestCore;
use serde_json::json;

const PASSWORD: &str = "pw-Kq7!zR2w";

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

fn core() -> TestCore {
    let c = common::start();
    c.set_password(PASSWORD);
    c
}

fn get(c: &TestCore, path: &str) -> common::Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

#[test]
fn lists_the_home_folder_and_a_given_one() {
    let c = core();
    let home = c.home();
    fs::create_dir_all(home.join("work").join("inner")).unwrap();
    fs::create_dir(home.join("Alpha")).unwrap();
    fs::write(home.join("file.txt"), "").unwrap();

    let r = get(&c, "/api/dirs");
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    assert_eq!(body["path"], home.display().to_string());
    let dirs: Vec<&str> = body["dirs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    assert!(
        dirs.contains(&"Alpha") && dirs.contains(&"work"),
        "{dirs:?}"
    );
    assert!(!dirs.contains(&"file.txt"), "{dirs:?}");
    let alpha = dirs.iter().position(|d| *d == "Alpha").unwrap();
    let work = dirs.iter().position(|d| *d == "work").unwrap();
    assert!(alpha < work, "{dirs:?}");
    assert!(!body["roots"].as_array().unwrap().is_empty());

    let work = home.join("work");
    let r = get(
        &c,
        &format!("/api/dirs?path={}", encode(&work.display().to_string())),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["dirs"], json!(["inner"]));
    assert_eq!(r.json()["parent"], home.display().to_string());
    let r = get(&c, &format!("/api/dirs?path={}", encode("~/work")));
    assert_eq!(r.json()["dirs"], json!(["inner"]), "{}", r.body);
}

#[test]
fn errors_and_sign_in() {
    let c = core();
    let home = c.home();
    fs::write(home.join("file.txt"), "").unwrap();
    for (path, status, code) in [
        ("relative".to_string(), 400, "DIR_NOT_ABSOLUTE"),
        (
            home.join("missing").display().to_string(),
            404,
            "DIR_NOT_FOUND",
        ),
        (
            home.join("file.txt").display().to_string(),
            400,
            "NOT_A_DIR",
        ),
    ] {
        let r = get(&c, &format!("/api/dirs?path={}", encode(&path)));
        assert_eq!(r.status, status, "{path}: {}", r.body);
        assert_eq!(r.code(), code, "{path}");
    }
    let r = c.get("/api/dirs");
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "UNAUTHORIZED");
}
