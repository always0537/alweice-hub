//! `alweice-hub password set`, and signing in with what it set, as processes.

mod common;

use std::fs;
use std::path::Path;

use common::{Core, files_under, http, password_set};

const PASSWORD: &str = "pw-Zt4#mQ9v";

fn auth_rows(data: &Path) -> (i64, i64) {
    hub_core::store::open(data)
        .unwrap()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM auth), (SELECT COUNT(*) FROM login_sessions)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn rejects(input: &str, message: &str) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let out = password_set(&data, input);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.trim_end().ends_with(message), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_eq!(auth_rows(&data).0, 0);
}

#[test]
fn different_entries_are_refused() {
    rejects("abcdefgh\nabcdefgx\n", "Passwords don't match.");
}

#[test]
fn seven_characters_are_refused() {
    rejects(
        "abcdefg\nabcdefg\n",
        "Password must be at least 8 characters.",
    );
}

#[test]
fn over_1024_characters_are_refused() {
    let long = "a".repeat(1025);
    rejects(
        &format!("{long}\n{long}\n"),
        "Password must be at most 1024 characters.",
    );
}

#[test]
fn a_missing_second_entry_is_refused() {
    rejects("abcdefgh\n", "Passwords don't match.");
}

#[test]
fn set_without_a_core_running() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let out = password_set(&data, &format!("{PASSWORD}\r\n{PASSWORD}\r\n"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "Password set."
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Password: ") && stderr.contains("Repeat password: "),
        "{stderr}"
    );
    assert_eq!(auth_rows(&data), (1, 0));
}

fn login(port: u16, password: &str) -> common::Resp {
    let body = serde_json::json!({ "password": password }).to_string();
    http(
        port,
        "POST",
        "/api/auth/login",
        &[("Content-Type", "application/json")],
        Some(&body),
    )
}

fn cookie_of(r: &common::Resp) -> String {
    let set = r.headers("set-cookie");
    set[0].split(';').next().unwrap().to_string()
}

#[test]
fn set_while_the_core_runs_signs_everyone_out() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let core = Core::serve(&data, dir.path());
    assert_eq!(login(core.port, PASSWORD).status, 403);
    assert!(
        password_set(&data, &format!("{PASSWORD}\n{PASSWORD}\n"))
            .status
            .success()
    );
    let r = login(core.port, PASSWORD);
    assert_eq!(r.status, 204);
    let cookie = cookie_of(&r);
    let check = |cookie: &str| {
        http(
            core.port,
            "GET",
            "/api/nonexistent",
            &[("Cookie", cookie)],
            None,
        )
        .status
    };
    assert_eq!(check(&cookie), 404);
    assert!(
        password_set(&data, "another pw\nanother pw\n")
            .status
            .success()
    );
    assert_eq!(check(&cookie), 401);
    assert_eq!(auth_rows(&data), (1, 0));
}

#[test]
fn the_token_of_an_earlier_run_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    assert!(
        password_set(&data, &format!("{PASSWORD}\n{PASSWORD}\n"))
            .status
            .success()
    );
    let token_file = data.join("token");
    let core = Core::serve(&data, dir.path());
    let old = fs::read_to_string(&token_file).unwrap();
    drop(core);
    let core = Core::serve(&data, dir.path());
    let new = fs::read_to_string(&token_file).unwrap();
    let call = |token: &str| {
        let auth = format!("Bearer {token}");
        http(
            core.port,
            "GET",
            "/api/nonexistent",
            &[("Authorization", &auth)],
            None,
        )
        .status
    };
    assert_eq!(call(&new), 404);
    assert_eq!(call(&old), 401);
    // Setting the password does not change the token.
    assert!(
        password_set(&data, "another pw\nanother pw\n")
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&token_file).unwrap(), new);
    assert_eq!(call(&new), 404);
}

#[test]
fn the_password_is_never_written_or_printed() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let set = password_set(&data, &format!("{PASSWORD}\n{PASSWORD}\n"));
    assert!(set.status.success());
    let mut core = Core::serve(&data, dir.path());
    assert_eq!(login(core.port, "a wrong password").status, 401);
    let r = login(core.port, PASSWORD);
    assert_eq!(r.status, 204);
    let cookie = cookie_of(&r);
    let cookie_value = cookie.split_once('=').unwrap().1.to_string();
    assert_eq!(
        http(
            core.port,
            "GET",
            "/api/auth/state",
            &[("Cookie", &cookie)],
            None
        )
        .json()["signedIn"],
        true
    );
    let r = http(
        core.port,
        "POST",
        "/api/auth/logout",
        &[("Cookie", &cookie), ("Content-Type", "application/json")],
        None,
    );
    assert_eq!(r.status, 204);
    let _ = core.child.kill();
    let _ = core.child.wait();
    let mut printed = String::from_utf8_lossy(&set.stdout).into_owned();
    printed.push_str(&String::from_utf8_lossy(&set.stderr));
    printed.push_str(&core.first_lines.join("\n"));
    printed.push_str(&core.rest_of_stdout());
    printed.push_str(&core.stderr());

    let token = fs::read_to_string(data.join("token")).unwrap();
    assert!(!printed.contains(PASSWORD));
    assert!(!printed.contains(&cookie_value));
    assert!(!printed.contains(&token));
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(!log.contains(&token));
    for f in files_under(&data) {
        let bytes = fs::read(&f).unwrap();
        for secret in [PASSWORD, cookie_value.as_str()] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{} holds a secret",
                f.display()
            );
        }
    }
}
