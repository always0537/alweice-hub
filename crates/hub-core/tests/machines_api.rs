//! `/api/machines*` (PRD-33 C5). Most tests need no machine to reach: their machines are rows
//! whose target nobody listens on, so they go offline right after the core starts.

#![cfg(feature = "test-hooks")]

mod common;

use std::net::TcpListener;

use common::{JSON, Resp, TestCore, origin, sign_in};

/// A core with a password and an ssh config of its own holding `ssh_config`.
fn core(ssh_config: &str) -> TestCore {
    let mut c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, ssh_config).unwrap();
    c.ssh_config = Some(config);
    c.restart();
    c
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A `machines` row whose target nobody listens on. Takes effect on `restart()`.
fn add_row(c: &TestCore, id: &str, name: &str, created_at: i64) {
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key,
                                   os, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, 'linux', ?6)",
            rusqlite::params![
                id,
                name,
                format!("user@127.0.0.1:{}", free_port()),
                format!("alweice-{id}"),
                format!("pending-{id}"),
                created_at
            ],
        )
        .unwrap();
}

/// A request signed in as the browser: the cookie, and for a write the page's `Origin` and a
/// JSON body.
fn browser(c: &TestCore, cookie: &str, method: &str, path: &str, body: Option<&str>) -> Resp {
    let origin = origin(c);
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(("Origin", &origin));
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// The same with the CLI's token.
fn with_token(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str())];
    if method != "GET" {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

#[test]
fn the_list_has_every_machine_oldest_first_and_the_config_hosts() {
    let mut c = core("Host a b\n  User x\nHost *\n  ServerAliveInterval 5\n");
    add_row(&c, "m-new", "new", 20);
    add_row(&c, "m-old", "old", 10);
    c.restart();
    let cookie = sign_in(&c);

    let by_cookie = browser(&c, &cookie, "GET", "/api/machines", None);
    assert_eq!(by_cookie.status, 200, "{}", by_cookie.body);
    let by_token = with_token(&c, "GET", "/api/machines", None);
    assert_eq!(by_token.status, 200, "{}", by_token.body);
    for body in [by_cookie.json(), by_token.json()] {
        assert_eq!(body["configHosts"], serde_json::json!(["a", "b"]));
        let list = body["machines"].as_array().unwrap();
        let ids: Vec<&str> = list.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["m-old", "m-new"]);
        for m in list {
            let mut keys: Vec<&str> = m.as_object().unwrap().keys().map(String::as_str).collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                [
                    "actions",
                    "compatible",
                    "id",
                    "name",
                    "os",
                    "reason",
                    "remoteApi",
                    "remoteVersion",
                    "state",
                    "target",
                    "warnings"
                ]
            );
        }
        assert_eq!(list[0]["name"], "old");
        assert_eq!(list[0]["os"], "linux");
    }
}

#[test]
fn no_machines_is_an_empty_list() {
    let c = core("Host dev-box\n");
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "GET", "/api/machines", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        serde_json::json!({"machines": [], "configHosts": ["dev-box"]})
    );
}
