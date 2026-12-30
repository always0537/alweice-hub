//! `/api/machines*` (PRD-33 C5). Most tests need no machine to reach: their machines are rows
//! whose target nobody listens on, so they go offline right after the core starts. The rest run
//! against the sshd container (`common::machines`; needs `HUB_TEST_SSHD_IMAGE`), those with a
//! remote hub on Linux only.

#![cfg(feature = "testing")]

mod common;

use std::time::{Duration, Instant};

use common::machines::{
    CONNECT_WITHIN, Rig, browser, eventually, free_port, listens, rig, with_token,
};
use common::{Resp, Socket, TestCore, files_under, next, read_message, sign_in, try_connect};
use hub_machines::machines::{MachineState, Reason};
use hub_ssh::testing::{Account, PASSWORD, Sshd};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message};

/// A core with a password and an ssh config of its own holding `ssh_config`.
fn core(ssh_config: &str) -> TestCore {
    let mut c = common::start();
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, ssh_config).unwrap();
    c.hooks_mut().ssh_config = Some(config);
    c.restart();
    c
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
                    "features",
                    "hasUpdate",
                    "id",
                    "name",
                    "newerThanLocal",
                    "os",
                    "reason",
                    "remoteApi",
                    "remoteVersion",
                    "state",
                    "target",
                    "update",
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
    // `latest`, `local` and `batch` (PRD-35) are `tests/update_api.rs`'.
    let body = r.json();
    assert_eq!(body["machines"], serde_json::json!([]));
    assert_eq!(body["configHosts"], serde_json::json!(["dev-box"]));
}

fn machines(c: &TestCore) -> Value {
    let r = with_token(c, "GET", "/api/machines", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn listed(c: &TestCore, id: &str) -> Option<Value> {
    machines(c)["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .cloned()
}

/// Waits until every machine has gone offline after the start (it then has a reason).
fn wait_offline(c: &TestCore) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let list = machines(c);
        let all = list["machines"].as_array().unwrap();
        if all
            .iter()
            .all(|m| m["state"] == "offline" && !m["reason"].is_null())
        {
            return;
        }
        assert!(Instant::now() < deadline, "not offline: {list}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A core with machine `m` (named `box`), offline.
fn core_with_machine() -> TestCore {
    let mut c = core("");
    add_row(&c, "m", "box", 1);
    c.restart();
    wait_offline(&c);
    c
}

fn db_name(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row("SELECT name FROM machines WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .unwrap()
}

/// Every event from the start of this run up to and with the first of `kind`.
fn events_until(c: &TestCore, kind: &str) -> Vec<Value> {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut events = Vec::new();
    loop {
        let event = next(&mut socket);
        let done = event["type"] == kind;
        events.push(event);
        if done {
            return events;
        }
    }
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

#[test]
fn renaming_takes_a_browser() {
    let c = core_with_machine();
    let r = with_token(&c, "PATCH", "/api/machines/m", Some(r#"{"name":"gpu"}"#));
    assert_eq!(
        (r.status, r.code()),
        (403, "BROWSER_ONLY".into()),
        "{}",
        r.body
    );
    assert_eq!(db_name(&c, "m").as_deref(), Some("box"));
    assert_eq!(listed(&c, "m").unwrap()["name"], "box");
}

#[test]
fn renaming_a_machine_not_on_the_list_is_machine_not_found() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "PATCH",
        "/api/machines/nope",
        Some(r#"{"name":"gpu"}"#),
    );
    assert_eq!(
        (r.status, r.code()),
        (404, "MACHINE_NOT_FOUND".into()),
        "{}",
        r.body
    );
}

#[test]
fn renaming_changes_the_name_and_says_so() {
    let c = core_with_machine();
    let before = listed(&c, "m").unwrap();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "PATCH",
        "/api/machines/m",
        Some(r#"{"name":"  gpu  "}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let mut expected = before.clone();
    expected["name"] = "gpu".into();
    // The answer is the machine without what only the list adds (PRD-35).
    let mut answered = expected.clone();
    for key in ["update", "hasUpdate", "newerThanLocal"] {
        answered.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(r.json(), answered);
    assert_eq!(db_name(&c, "m").as_deref(), Some("gpu"));
    assert_eq!(listed(&c, "m").unwrap(), expected);
    let m = c
        .machines()
        .list()
        .into_iter()
        .find(|v| v.id == "m")
        .unwrap();
    assert_eq!(m.name, "gpu");

    let events = events_until(&c, "machine.renamed");
    let renamed = events.last().unwrap();
    assert_eq!(renamed["machine"], "local");
    assert_eq!(renamed["session"], Value::Null);
    assert_eq!(renamed["data"], json!({"id": "m", "name": "gpu"}));
    // Only the start's: connecting, then offline.
    let states: Vec<&Value> = of_type(&events, "machine.state")
        .into_iter()
        .map(|e| &e["data"]["state"])
        .collect();
    assert_eq!(states, [&json!("connecting"), &json!("offline")]);
}

#[test]
fn a_bad_name_changes_nothing() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let long = json!({ "name": "a".repeat(41) }).to_string();
    for body in [r#"{"name":"   "}"#, long.as_str(), r#"{"name":5}"#] {
        let r = browser(&c, &cookie, "PATCH", "/api/machines/m", Some(body));
        assert_eq!((r.status, r.code()), (400, "INVALID_NAME".into()), "{body}");
        assert_eq!(
            r.json()["error"]["message"],
            "A machine name is 1 to 40 characters."
        );
    }
    assert_eq!(db_name(&c, "m").as_deref(), Some("box"));
    assert_eq!(listed(&c, "m").unwrap()["name"], "box");
}

const KEY_M: &str =
    "alweice-m ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm";
const KEY_OTHER: &str = "alweice-other ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOoooooooooooooooooooooooooooooooooooooooooo";

fn known_hosts(c: &TestCore) -> std::path::PathBuf {
    c.data_dir().join("ssh").join("known_hosts")
}

fn write_known_hosts(c: &TestCore) {
    std::fs::create_dir_all(known_hosts(c).parent().unwrap()).unwrap();
    std::fs::write(known_hosts(c), format!("{KEY_OTHER}\n{KEY_M}\n")).unwrap();
}

fn db_rows(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM machines", [], |r| r.get(0))
        .unwrap()
}

/// The writes of the machine routes besides renaming, with a body each takes.
fn other_writes(id: &str) -> [(&'static str, String, &'static str); 5] {
    [
        ("DELETE", format!("/api/machines/{id}"), "{}"),
        ("POST", format!("/api/machines/{id}/connect"), "{}"),
        ("POST", format!("/api/machines/{id}/host-key/probe"), "{}"),
        (
            "POST",
            format!("/api/machines/{id}/host-key"),
            r#"{"probe":"01JF0000000000000000000000"}"#,
        ),
        (
            "POST",
            format!("/api/machines/{id}/trust-build"),
            r#"{"build":"unknown"}"#,
        ),
    ]
}

#[test]
fn removing_connecting_and_host_keys_take_a_browser() {
    let c = core_with_machine();
    write_known_hosts(&c);
    let before = listed(&c, "m").unwrap();
    for (method, path, body) in other_writes("m").iter() {
        let r = with_token(&c, method, path, Some(body));
        assert_eq!(
            (r.status, r.code()),
            (403, "BROWSER_ONLY".into()),
            "{method} {path}: {}",
            r.body
        );
    }
    assert_eq!(db_rows(&c), 1);
    assert_eq!(listed(&c, "m").unwrap(), before);
    assert_eq!(
        std::fs::read_to_string(known_hosts(&c)).unwrap(),
        format!("{KEY_OTHER}\n{KEY_M}\n")
    );
}

#[test]
fn the_writes_on_a_machine_not_on_the_list_are_machine_not_found() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    for (method, path, body) in other_writes("nope").iter() {
        let r = browser(&c, &cookie, method, path, Some(body));
        assert_eq!(
            (r.status, r.code()),
            (404, "MACHINE_NOT_FOUND".into()),
            "{method} {path}: {}",
            r.body
        );
    }
    assert_eq!(db_rows(&c), 1);
}

#[test]
fn removing_takes_the_machine_and_its_host_key_off_this_hub() {
    let mut c = core("");
    add_row(&c, "m", "box", 1);
    add_row(&c, "other", "other", 2);
    c.restart();
    wait_offline(&c);
    write_known_hosts(&c);
    let cookie = sign_in(&c);

    let r = browser(&c, &cookie, "DELETE", "/api/machines/m", None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(db_name(&c, "m"), None);
    assert_eq!(db_name(&c, "other").as_deref(), Some("other"));
    assert!(listed(&c, "m").is_none());
    assert!(c.machines().get(&"m".to_string()).is_none());
    assert_eq!(
        std::fs::read_to_string(known_hosts(&c)).unwrap(),
        format!("{KEY_OTHER}\n")
    );
    let events = events_until(&c, "machine.removed");
    let removed = events.last().unwrap();
    assert_eq!(removed["machine"], "local");
    assert_eq!(removed["data"], json!({"id": "m", "name": "box"}));

    // Gone for good: not back after a restart, and a second removal finds nothing.
    let r = browser(&c, &cookie, "DELETE", "/api/machines/m", None);
    assert_eq!(r.code(), "MACHINE_NOT_FOUND");
    c.restart();
    assert!(listed(&c, "m").is_none());
    assert!(listed(&c, "other").is_some());
}

#[test]
fn a_reconnect_password_must_be_a_non_empty_string() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    for body in [
        r#"{"password":""}"#,
        r#"{"password":5}"#,
        r#"{"password":null}"#,
        "[]",
    ] {
        let r = browser(&c, &cookie, "POST", "/api/machines/m/connect", Some(body));
        assert_eq!((r.status, r.code()), (400, "BAD_REQUEST".into()), "{body}");
    }
}

#[test]
fn reconnecting_answers_at_once_and_tries_in_the_background() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "POST", "/api/machines/m/connect", Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    // The start's attempt, then this one: nobody listens, so offline again.
    let mut socket = try_connect(&c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut states = Vec::new();
    while states.len() < 4 {
        let event = next(&mut socket);
        if event["type"] == "machine.state" {
            states.push(event["data"]["state"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(states, ["connecting", "offline", "connecting", "offline"]);
}

// ---- against the sshd container ----

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee kept@box";

/// An event socket that gets only what comes from now on.
fn watch(c: &TestCore) -> Socket {
    let mut socket =
        try_connect(c, "since=999999999999", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The `data` of the next `n` `machine.state` events of `id`; read timeouts in between are
/// waited out up to `within`.
fn next_states(socket: &mut Socket, id: &str, n: usize, within: Duration) -> Vec<Value> {
    let deadline = Instant::now() + within;
    let mut out = Vec::new();
    while out.len() < n {
        assert!(Instant::now() < deadline, "not within {within:?}: {out:?}");
        match read_message(socket) {
            Ok(Message::Text(text)) => {
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] == "machine.state" && event["data"]["id"] == id {
                    out.push(event["data"].clone());
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => panic!("{e}"),
        }
    }
    out
}

fn state_of(data: &Value) -> (&str, &Value) {
    (data["state"].as_str().unwrap(), &data["reason"])
}

/// A signed-in browser of the rig's core (after its last `restart()`).
fn rig_cookie(r: &Rig) -> String {
    r.c.set_password(common::live::PASSWORD);
    sign_in(&r.c)
}

fn connect_body(password: Option<&str>) -> String {
    match password {
        Some(p) => json!({ "password": p }).to_string(),
        None => "{}".to_string(),
    }
}

/// `pwuser`'s `authorized_keys`: one line that is not the hub's.
fn give_pwuser_a_key(r: &Rig) {
    let out = r.sshd.exec(
        Account::Password,
        &format!(
            "mkdir -p ~/.ssh && chmod 700 ~/.ssh && echo '{OTHER_KEY}' > ~/.ssh/authorized_keys \
             && chmod 600 ~/.ssh/authorized_keys"
        ),
    );
    assert!(out.status.success(), "{out:?}");
}

fn pwuser_keys(r: &Rig) -> String {
    let out = r.sshd.exec(Account::Password, "cat ~/.ssh/authorized_keys");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The key part (type and base64) of the hub's public key.
fn hub_public_key(r: &Rig) -> String {
    let text = std::fs::read_to_string(r.c.data_dir().join("ssh").join("id_ed25519.pub")).unwrap();
    text.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

/// No file under the core's folder (the database, the log, the ssh files) holds `secret`.
fn nowhere_on_disk(r: &Rig, secret: &str) {
    for file in files_under(r.c.dir.path()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{} holds the password",
            file.display()
        );
    }
}

#[test]
fn removing_a_connected_machine_leaves_its_hub_running() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let port = r.local_port("m");
    assert!(r.remote_cat());
    let cookie = rig_cookie(&r);

    let resp = browser(&r.c, &cookie, "DELETE", "/api/machines/m", None);
    assert_eq!(resp.status, 204, "{}", resp.body);
    assert!(r.c.machines().list().is_empty());
    eventually(Duration::from_secs(10), "the forward's port closed", || {
        !listens(port)
    });
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());
    let status = r.sshd.hub_status(Account::Key);
    assert_eq!(status["running"], true, "{status}");
}

#[test]
fn reconnecting_connects_an_offline_machine() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    r.disconnect("m", Reason::Disconnected);
    let cookie = rig_cookie(&r);
    let mut socket = watch(&r.c);

    let resp = browser(&r.c, &cookie, "POST", "/api/machines/m/connect", Some("{}"));
    assert_eq!(resp.status, 202, "{}", resp.body);
    assert_eq!(resp.json(), json!({}));
    let states = next_states(&mut socket, "m", 2, CONNECT_WITHIN);
    let states: Vec<&str> = states.iter().map(|s| state_of(s).0).collect();
    assert_eq!(states, ["connecting", "connected"]);
}

/// A machine for `pwuser`, whose `authorized_keys` does not have the hub's key: offline,
/// `auth_failed`. With `remote_hub` (when there is a Linux `alweice-hub`), `pwuser` has a hub.
fn password_rig() -> Option<(Rig, bool)> {
    let mut r = rig(false)?;
    let remote_hub = Sshd::linux_exe().is_some();
    if remote_hub {
        r.sshd.install_hub(Account::Password);
    }
    give_pwuser_a_key(&r);
    r.add_container_as("m", Account::Password);
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(view.reason, Some(Reason::AuthFailed), "{}", r.log());
    Some((r, remote_hub))
}

#[test]
fn reconnecting_with_the_password_puts_the_hubs_key_there() {
    let Some((mut r, remote_hub)) = password_rig() else {
        return;
    };
    let cookie = rig_cookie(&r);
    let mut socket = watch(&r.c);
    let body = connect_body(Some(PASSWORD));
    let resp = browser(
        &r.c,
        &cookie,
        "POST",
        "/api/machines/m/connect",
        Some(&body),
    );
    assert_eq!(resp.status, 202, "{}", resp.body);
    let states = next_states(&mut socket, "m", 2, CONNECT_WITHIN);
    assert_eq!(state_of(&states[0]).0, "connecting");
    if remote_hub {
        assert_eq!(state_of(&states[1]).0, "connected", "{}", r.log());
    } else {
        // The key is in; only the hub this container lacks stops it.
        assert_eq!(
            state_of(&states[1]),
            ("offline", &json!("hub_missing")),
            "{}",
            r.log()
        );
    }
    let keys = pwuser_keys(&r);
    assert!(keys.contains(OTHER_KEY), "{keys}");
    assert!(keys.contains(&hub_public_key(&r)), "{keys}");
    assert_eq!(keys.lines().count(), 2, "{keys}");
    nowhere_on_disk(&r, PASSWORD);

    // From now on the hub's key logs in.
    r.c.restart();
    if remote_hub {
        r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    } else {
        let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
        assert_eq!(view.reason, Some(Reason::HubMissing));
    }
    nowhere_on_disk(&r, PASSWORD);
}

#[test]
fn a_wrong_password_is_auth_failed() {
    let Some((r, _)) = password_rig() else {
        return;
    };
    let cookie = rig_cookie(&r);
    let wrong = "not-the-Pw-91";
    let mut socket = watch(&r.c);
    let body = connect_body(Some(wrong));
    let resp = browser(
        &r.c,
        &cookie,
        "POST",
        "/api/machines/m/connect",
        Some(&body),
    );
    assert_eq!(resp.status, 202, "{}", resp.body);
    let states = next_states(&mut socket, "m", 2, CONNECT_WITHIN);
    assert_eq!(state_of(&states[0]).0, "connecting");
    assert_eq!(state_of(&states[1]), ("offline", &json!("auth_failed")));
    assert_eq!(states[1]["actions"], json!(["password"]));
    assert_eq!(pwuser_keys(&r).trim(), OTHER_KEY);
    nowhere_on_disk(&r, wrong);
}

fn db_alias(c: &TestCore, id: &str) -> String {
    c.db()
        .query_row(
            "SELECT host_key_alias FROM machines WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn accepting_an_unknown_probe_is_probe_expired() {
    let c = core_with_machine();
    write_known_hosts(&c);
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines/m/host-key",
        Some(r#"{"probe":"nope"}"#),
    );
    assert_eq!(
        (r.status, r.code()),
        (404, "PROBE_EXPIRED".into()),
        "{}",
        r.body
    );
    assert_eq!(
        r.json()["error"]["message"],
        "That host key check has expired. Check the host key again."
    );
    let r = browser(&c, &cookie, "POST", "/api/machines/m/host-key", Some("{}"));
    assert_eq!(
        (r.status, r.code()),
        (400, "BAD_REQUEST".into()),
        "{}",
        r.body
    );
    assert_eq!(db_alias(&c, "m"), "alweice-m");
    assert_eq!(
        std::fs::read_to_string(known_hosts(&c)).unwrap(),
        format!("{KEY_OTHER}\n{KEY_M}\n")
    );
}

#[test]
fn checking_the_host_key_of_a_machine_nobody_answers_for_is_unreachable() {
    let c = core_with_machine();
    let before = listed(&c, "m").unwrap();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines/m/host-key/probe",
        Some("{}"),
    );
    // No ssh on this machine is the other answer that keeps the app usable.
    assert!(
        matches!(
            (r.status, r.code().as_str()),
            (424, "UNREACHABLE") | (409, "SSH_MISSING")
        ),
        "{} {}",
        r.status,
        r.body
    );
    assert_eq!(listed(&c, "m").unwrap(), before);
}

fn host_key_lines(r: &Rig) -> String {
    std::fs::read_to_string(r.c.data_dir().join("ssh").join("known_hosts")).unwrap()
}

fn has_alias(known_hosts: &str, alias: &str) -> bool {
    known_hosts
        .lines()
        .any(|line| line.split_whitespace().next() == Some(alias))
}

fn probe(r: &Rig, cookie: &str, id: &str) -> Value {
    let path = format!("/api/machines/{id}/host-key/probe");
    let resp = browser(&r.c, cookie, "POST", &path, Some("{}"));
    assert_eq!(resp.status, 200, "{}", resp.body);
    resp.json()
}

fn accept(r: &Rig, cookie: &str, id: &str, probe: &Value) -> Resp {
    let path = format!("/api/machines/{id}/host-key");
    let body = json!({ "probe": probe["probe"] }).to_string();
    browser(&r.c, cookie, "POST", &path, Some(&body))
}

#[test]
fn a_changed_host_key_is_checked_then_accepted() {
    let remote_hub = Sshd::linux_exe().is_some();
    let Some(mut r) = rig(remote_hub) else {
        return;
    };
    r.add_container("m");
    r.insert(
        "other",
        &format!("keyuser@127.0.0.1:{}", free_port()),
        "alweice-other",
        None,
    );
    r.sshd.replace_host_key();
    // The clock goes past a probe's 10 minutes; the browser must not lock meanwhile.
    r.c.base_hooks_mut().lock_idle_secs = Some(24 * 3600);
    r.c.restart();
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(view.reason, Some(Reason::HostKeyChanged));
    let old_alias = db_alias(&r.c, "m");
    let before = host_key_lines(&r);
    assert!(has_alias(&before, &old_alias), "{before}");
    let cookie = rig_cookie(&r);
    let unchanged = |r: &Rig| {
        assert_eq!(db_alias(&r.c, "m"), old_alias);
        assert_eq!(host_key_lines(r), before);
    };

    // An expired probe.
    let old = probe(&r, &cookie, "m");
    r.c.clock.advance(10 * 60 + 1);
    let resp = accept(&r, &cookie, "m", &old);
    assert_eq!(resp.code(), "PROBE_EXPIRED", "{}", resp.body);
    unchanged(&r);

    // The check shows the new key and changes nothing yet.
    let checked = probe(&r, &cookie, "m");
    assert!(ulid::Ulid::from_string(checked["probe"].as_str().unwrap()).is_ok());
    assert_eq!(checked["fingerprint"], r.sshd.host_fingerprint());
    assert_eq!(checked["keyType"], "ssh-ed25519");
    assert_eq!(checked.as_object().unwrap().len(), 3, "{checked}");
    let view = r.view("m");
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HostKeyChanged))
    );
    unchanged(&r);

    // Another machine cannot use it; it still works for its own.
    let resp = accept(&r, &cookie, "other", &checked);
    assert_eq!(resp.code(), "PROBE_EXPIRED", "{}", resp.body);
    unchanged(&r);
    assert_eq!(db_alias(&r.c, "other"), "alweice-other");

    let mut socket = watch(&r.c);
    let resp = accept(&r, &cookie, "m", &checked);
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert_eq!(resp.json(), json!({}));
    let new_alias = db_alias(&r.c, "m");
    assert_ne!(new_alias, old_alias);
    let after = host_key_lines(&r);
    assert!(!has_alias(&after, &old_alias), "{after}");
    assert!(has_alias(&after, &new_alias), "{after}");
    let states = next_states(&mut socket, "m", 2, CONNECT_WITHIN);
    assert_eq!(state_of(&states[0]).0, "connecting");
    if remote_hub {
        assert_eq!(state_of(&states[1]).0, "connected", "{}", r.log());
    } else {
        // The key is trusted; only the hub this container lacks stops it.
        assert_eq!(
            state_of(&states[1]),
            ("offline", &json!("hub_missing")),
            "{}",
            r.log()
        );
    }
    // Used up.
    let resp = accept(&r, &cookie, "m", &checked);
    assert_eq!(resp.code(), "PROBE_EXPIRED", "{}", resp.body);
}

#[test]
fn a_connected_machine_is_renamed_then_removed_without_losing_its_hub() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let cookie = rig_cookie(&r);

    // Renaming keeps the connection: the same forward, no state event.
    let port = r.local_port("m");
    let mut socket = watch(&r.c);
    let resp = browser(
        &r.c,
        &cookie,
        "PATCH",
        "/api/machines/m",
        Some(r#"{"name":"gpu"}"#),
    );
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert_eq!(resp.json()["state"], "connected");
    assert_eq!(resp.json()["name"], "gpu");
    assert_eq!(r.local_port("m"), port);
    // The next event on the socket is the rename itself.
    let event = next(&mut socket);
    assert_eq!(
        (event["type"].as_str(), &event["data"]),
        (Some("machine.renamed"), &json!({"id": "m", "name": "gpu"}))
    );

    // The new name lasts; the machine connects again under it.
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    assert_eq!(listed(&r.c, "m").unwrap()["name"], "gpu");

    let cookie = rig_cookie(&r);
    let port = r.local_port("m");
    let mut socket = watch(&r.c);
    let resp = browser(&r.c, &cookie, "DELETE", "/api/machines/m", None);
    assert_eq!(resp.status, 204, "{}", resp.body);
    let mut removed = None;
    while removed.is_none() {
        let event = next(&mut socket);
        if event["type"] == "machine.removed" {
            removed = Some(event);
        }
    }
    assert_eq!(removed.unwrap()["data"], json!({"id": "m", "name": "gpu"}));
    eventually(Duration::from_secs(10), "the forward's port closed", || {
        !listens(port)
    });
    eventually(Duration::from_secs(10), "no remote cat", || !r.remote_cat());
    assert_eq!(r.sshd.hub_status(Account::Key)["running"], true);
    r.c.restart();
    assert!(listed(&r.c, "m").is_none());
}

#[test]
fn a_connected_machine_lists_the_features_of_its_core() {
    let a = core("");
    let b = common::start();
    common::machines::connect_to(&a, "m1", &b);
    let m1 = listed(&a, "m1").unwrap();
    assert_eq!(
        m1["features"],
        json!([
            "files",
            "files-manage",
            "files-transfer",
            "files-edit",
            "send-pictures",
            "plugins",
            "project-plugins",
            "plugin-updates",
            "plugin-settings",
            "plugin-auto-update",
            "request-replies",
            "service-tools"
        ])
    );
}

#[test]
fn only_the_program_that_is_held_can_be_chosen() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let path = "/api/machines/m/trust-build";
    let r = browser(&c, &cookie, "POST", path, Some(r#"{"build":"unknown"}"#));
    assert_eq!((r.status, r.code()), (409, "BUILD_CHANGED".into()));
    let r = browser(&c, &cookie, "POST", path, Some("{}"));
    assert_eq!((r.status, r.code()), (400, "BAD_REQUEST".into()));
}
