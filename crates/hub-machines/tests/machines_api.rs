#![cfg(feature = "testing")]

mod common;

use std::time::{Duration, Instant};

use common::machines::{
    CONNECT_WITHIN, Rig, browser, eventually, free_port, listens, rig, with_token,
};
use common::{JSON, Resp, Socket, TestCore, files_under, next, read_message, sign_in, try_connect};
use hub_machines::machines::{MachineState, Reason};
use hub_platform::{HostOs, find_executable};
use hub_ssh::testing::{Account, PASSWORD, Sshd};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message};

fn core(ssh_config: &str) -> TestCore {
    let mut c = common::start();
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, ssh_config).unwrap();
    c.hooks_mut().ssh_config = Some(config);
    c.restart();
    c
}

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
    let states: Vec<&Value> = of_type(&events, "machine.state")
        .into_iter()
        .map(|e| &e["data"]["state"])
        .collect();
    assert_eq!(states, [&json!("connecting"), &json!("offline")]);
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

const SCRIPT: &str = "/api/machines/m/script";

fn failing_script() -> String {
    let (shell, ends) = match hub_platform::host_os() {
        HostOs::Windows => ("cmd", r#"/d /c "echo no menu& exit 3""#),
        HostOs::Linux => ("sh", r#"-c "echo no menu; exit 3""#),
    };
    let shell = find_executable(shell, std::env::var_os("PATH").as_deref()).unwrap();
    format!("\"{}\" {ends}", shell.display())
}

#[test]
fn a_connection_script_and_its_error_are_for_a_browser_only() {
    let c = core_with_machine();
    c.set_password(common::live::PASSWORD);
    let body = json!({ "script": failing_script() }).to_string();
    for (method, body) in [("GET", None), ("PUT", Some(body.as_str()))] {
        let signed_out = c.req(method, SCRIPT, &[JSON], body);
        assert_eq!(signed_out.status, 401, "{method}: {}", signed_out.body);
        let by_token = with_token(&c, method, SCRIPT, body);
        let refused = (by_token.status, by_token.code());
        assert_eq!(refused, (403, "BROWSER_ONLY".into()), "{method}");
    }
    assert_eq!(listed(&c, "m").unwrap()["script"], Value::Null);

    let cookie = sign_in(&c);
    let set = browser(&c, &cookie, "PUT", SCRIPT, Some(&body));
    let kept = json!({"script": failing_script(), "error": null});
    assert_eq!((set.status, set.json()), (200, kept), "{}", set.body);
    let connect = "/api/machines/m/connect";
    let asked = browser(&c, &cookie, "POST", connect, Some("{}"));
    assert_eq!(asked.status, 202, "{}", asked.body);
    eventually(CONNECT_WITHIN, "the script failed", || {
        listed(&c, "m").unwrap()["script"] == "failed"
    });
    let told = browser(&c, &cookie, "GET", SCRIPT, None);
    let failed = json!({"script": failing_script(), "error": "no menu"});
    assert_eq!((told.status, told.json()), (200, failed));
    assert_eq!(told.header("cache-control"), Some("no-store"));

    let events = json!(events_until(&c, "machine.script"));
    for seen in [machines(&c), events] {
        let seen = seen.to_string();
        assert!(
            !seen.contains("no menu") && !seen.contains("exit 3"),
            "{seen}"
        );
    }

    let locked = browser(&c, &cookie, "POST", "/api/lock", Some("{}"));
    assert!(locked.status < 300, "{}", locked.body);
    for (method, body) in [("GET", None), ("PUT", Some(r#"{"script":null}"#))] {
        let refused = browser(&c, &cookie, method, SCRIPT, body);
        assert_eq!(refused.status, 423, "{method}: {}", refused.body);
    }
    assert_eq!(listed(&c, "m").unwrap()["script"], "failed");
}

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee kept@box";

fn watch(c: &TestCore) -> Socket {
    let mut socket =
        try_connect(c, "since=999999999999", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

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

fn hub_public_key(r: &Rig) -> String {
    let text = std::fs::read_to_string(r.c.data_dir().join("ssh").join("id_ed25519.pub")).unwrap();
    text.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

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

    r.c.restart();
    if remote_hub {
        r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    } else {
        let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
        assert_eq!(view.reason, Some(Reason::HubMissing));
    }
    nowhere_on_disk(&r, PASSWORD);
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

    let old = probe(&r, &cookie, "m");
    r.c.clock.advance(10 * 60 + 1);
    let resp = accept(&r, &cookie, "m", &old);
    assert_eq!(resp.code(), "PROBE_EXPIRED", "{}", resp.body);
    unchanged(&r);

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
        assert_eq!(
            state_of(&states[1]),
            ("offline", &json!("hub_missing")),
            "{}",
            r.log()
        );
    }
    let resp = accept(&r, &cookie, "m", &checked);
    assert_eq!(resp.code(), "PROBE_EXPIRED", "{}", resp.body);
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
