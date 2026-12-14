//! Adding a machine (PRD-33 C9): `POST /api/machines/probe` and `POST /api/machines`. The tests
//! that need a machine run against the sshd container (`common::machines`; needs
//! `HUB_TEST_SSHD_IMAGE`), those that put a hub on it on Linux only. A job is followed on the
//! event socket (`machine.add`) until it ends, never for a fixed time.

#![cfg(feature = "test-hooks")]

mod common;

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::machines::{Rig, browser, free_port, rig, with_token};
use common::{Socket, TestCore, files_under, next, read_message, sign_in, try_connect};
use hub_ssh::testing::{Account, PASSWORD, Sshd};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message};

/// The longest a job may take: deploying (300 s) and connecting (60 s).
const JOB_WITHIN: Duration = Duration::from_secs(360);

/// A core with a password and an empty ssh config of its own.
fn core() -> TestCore {
    let mut c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.ssh_config = Some(config);
    c.restart();
    c
}

/// Gives the rig's core the container's client key as its own, a password, and `ssh_config`;
/// restarts it and signs in. The cookie.
fn ready(r: &mut Rig, ssh_config: &str) -> String {
    r.sshd.put_hub_key(&r.c.data_dir());
    std::fs::write(r.c.ssh_config.clone().unwrap(), ssh_config).unwrap();
    r.c.set_password(common::live::PASSWORD);
    r.c.restart();
    sign_in(&r.c)
}

fn probe_body(target: &str) -> String {
    json!({ "target": target }).to_string()
}

/// `POST /api/machines/probe` for `target`, which must answer 200; its body.
fn probe(c: &TestCore, cookie: &str, target: &str) -> Value {
    let r = browser(
        c,
        cookie,
        "POST",
        "/api/machines/probe",
        Some(&probe_body(target)),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// `Host dev-box` going to the container as `keyuser`.
fn dev_box_config(sshd: &Sshd) -> String {
    format!(
        "Host dev-box\n  HostName 127.0.0.1\n  Port {}\n  User keyuser\n",
        sshd.port()
    )
}

fn add_body(probe: &str, name: &str, password: Option<&str>) -> String {
    let mut body = json!({ "probe": probe, "name": name });
    if let Some(password) = password {
        body["password"] = json!(password);
    }
    body.to_string()
}

/// `POST /api/machines`, which must answer 202; the job's id.
fn start(c: &TestCore, cookie: &str, probe: &str, name: &str, password: Option<&str>) -> String {
    let body = add_body(probe, name, password);
    let r = browser(c, cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(r.status, 202, "{}", r.body);
    let job = r.json()["job"].as_str().unwrap().to_string();
    assert_eq!(r.json(), json!({ "job": job }));
    job
}

/// An event socket that gets only what comes from now on.
fn watch(c: &TestCore) -> Socket {
    let mut socket =
        try_connect(c, "since=999999999999", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The `machine.add` events of `job` and every `machine.added`, read until `until` holds for
/// one of them (which is the last); read timeouts in between are waited out up to `within`.
fn read_job(
    socket: &mut Socket,
    job: &str,
    within: Duration,
    until: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let deadline = Instant::now() + within;
    let mut out = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "not within {within:?}: {out:?}");
        match read_message(socket) {
            Ok(Message::Text(text)) => {
                let event: Value = serde_json::from_str(&text).unwrap();
                let ours = (event["type"] == "machine.add" && event["data"]["job"] == job)
                    || event["type"] == "machine.added";
                if ours {
                    let stop = until(&event);
                    out.push(event);
                    if stop {
                        return out;
                    }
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
}

fn ended(event: &Value) -> bool {
    event["type"] == "machine.add" && event["data"]["status"] != "running"
}

/// The job's events up to its end.
fn until_end(socket: &mut Socket, job: &str) -> Vec<Value> {
    read_job(socket, job, JOB_WITHIN, ended)
}

/// The job's events up to `step` running (it must get there).
fn until_step(socket: &mut Socket, job: &str, step: &str) -> Vec<Value> {
    let events = read_job(socket, job, JOB_WITHIN, |e| {
        ended(e) || e["data"]["step"] == step
    });
    let last = events.last().unwrap();
    assert_eq!(last["data"]["step"], step, "{events:?}");
    events
}

/// The `data` of the job's last event, which must be `failed` with `code`.
fn assert_failed(events: &[Value], code: &str) -> Value {
    let last = &events.last().unwrap()["data"];
    assert_eq!(last["status"], "failed", "{events:?}");
    assert_eq!(last["error"]["code"], code, "{events:?}");
    last.clone()
}

fn rows(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM machines", [], |r| r.get(0))
        .unwrap()
}

/// The lines of the hub's `known_hosts` (none when there is no file).
fn host_key_lines(c: &TestCore) -> Vec<String> {
    std::fs::read_to_string(c.data_dir().join("ssh").join("known_hosts"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// The hash of every file under this user's `~/.ssh`.
fn own_ssh_files() -> BTreeMap<PathBuf, u64> {
    let home = hub_platform::native().home_dir().unwrap();
    files_under(&home.join(".ssh"))
        .into_iter()
        .map(|f| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::fs::read(&f).unwrap_or_default().hash(&mut h);
            (f, h.finish())
        })
        .collect()
}

/// No file under the core's folder (the database, the log, the ssh files) holds `secret`.
fn nowhere_on_disk(c: &TestCore, secret: &str) {
    for file in files_under(c.dir.path()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{} holds the password",
            file.display()
        );
    }
}

/// The key part (type and base64) of the hub's public key.
fn hub_public_key(c: &TestCore) -> String {
    let text = std::fs::read_to_string(c.data_dir().join("ssh").join("id_ed25519.pub")).unwrap();
    text.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee kept@box";

fn sh_ok(sshd: &Sshd, a: Account, script: &str) -> String {
    let out = sshd.exec(a, script);
    assert!(
        out.status.success(),
        "{script}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// ---- probing ----

#[test]
fn probing_shows_the_host_key_and_whether_the_keys_work() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let config = dev_box_config(&r.sshd);
    let cookie = ready(&mut r, &config);
    let port = r.sshd.port();

    let by_address = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let id = by_address["probe"].as_str().unwrap();
    assert_eq!(id.len(), 26, "a ULID: {id}");
    let mut rest = by_address.clone();
    rest.as_object_mut().unwrap().remove("probe");
    assert_eq!(
        rest,
        json!({
            "resolved": {"host": "127.0.0.1", "port": port, "user": "keyuser"},
            "keyType": "ssh-ed25519",
            "fingerprint": r.sshd.host_fingerprint(),
            "keyWorks": true,
            "suggestedName": "127.0.0.1",
        })
    );

    let by_alias = probe(&r.c, &cookie, "dev-box");
    assert_eq!(by_alias["suggestedName"], "dev-box");
    assert_eq!(by_alias["resolved"], by_address["resolved"]);
    assert_eq!(by_alias["keyWorks"], true);
    assert_ne!(by_alias["probe"], by_address["probe"]);

    let password_only = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    assert_eq!(password_only["keyWorks"], false);
    assert_eq!(password_only["resolved"]["user"], "pwuser");
    // Probing trusts nothing.
    assert!(host_key_lines(&r.c).is_empty());
}

#[test]
fn a_bad_target_is_invalid_target() {
    let c = core();
    let cookie = sign_in(&c);
    for body in [
        probe_body("-oProxyCommand=x"),
        probe_body(""),
        probe_body("a b"),
        "{}".to_string(),
        r#"{"target":5}"#.to_string(),
    ] {
        let r = browser(&c, &cookie, "POST", "/api/machines/probe", Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (400, "INVALID_TARGET".into()),
            "{body}"
        );
        assert_eq!(
            r.json()["error"]["message"],
            "Enter an SSH host from your config or user@host[:port]."
        );
    }
}

#[test]
fn probing_a_port_nobody_listens_on_is_unreachable() {
    let c = core();
    let cookie = sign_in(&c);
    let target = format!("user@127.0.0.1:{}", free_port());
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines/probe",
        Some(&probe_body(&target)),
    );
    assert_eq!(
        (r.status, r.code()),
        (502, "UNREACHABLE".into()),
        "{}",
        r.body
    );
}

#[test]
fn probing_a_machine_that_does_not_answer_is_timeout() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    r.sshd.disconnect_network();
    let body = probe_body(&r.sshd.target(Account::Key));
    let resp = browser(&r.c, &cookie, "POST", "/api/machines/probe", Some(&body));
    assert_eq!(
        (resp.status, resp.code()),
        (502, "TIMEOUT".into()),
        "{}",
        resp.body
    );
}

#[test]
fn the_writes_take_a_browser() {
    let c = core();
    let writes = [
        ("POST", "/api/machines/probe", probe_body("u@h")),
        ("POST", "/api/machines", add_body("p", "box", None)),
    ];
    for (method, path, body) in writes {
        let r = with_token(&c, method, path, Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (403, "BROWSER_ONLY".into()),
            "{method} {path}"
        );
    }
}

// ---- starting a job ----

#[test]
fn a_probe_nobody_made_is_probe_expired() {
    let c = core();
    let cookie = sign_in(&c);
    let body = add_body("nope", "box", None);
    let r = browser(&c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(
        (r.status, r.code()),
        (404, "PROBE_EXPIRED".into()),
        "{}",
        r.body
    );
}

#[test]
fn a_bad_name_is_invalid_name() {
    let c = core();
    let cookie = sign_in(&c);
    let long = "a".repeat(41);
    for name in ["", "   ", long.as_str()] {
        let body = add_body("nope", name, None);
        let r = browser(&c, &cookie, "POST", "/api/machines", Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (400, "INVALID_NAME".into()),
            "{name:?}"
        );
    }
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines",
        Some(r#"{"probe":"nope"}"#),
    );
    assert_eq!((r.status, r.code()), (400, "INVALID_NAME".into()));
}

#[test]
fn a_probe_older_than_ten_minutes_is_probe_expired() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    r.c.clock.advance(601);
    // A browser idle that long is locked.
    let cookie = sign_in(&r.c);
    let body = add_body(probed["probe"].as_str().unwrap(), "box", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!((resp.status, resp.code()), (404, "PROBE_EXPIRED".into()));
}

// ---- connect and system ----

#[test]
fn keys_that_do_not_work_need_the_password_then_a_wrong_one_is_auth_failed() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let before = own_ssh_files();
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    let probe_id = probed["probe"].as_str().unwrap();
    let mut socket = watch(&r.c);

    let job = start(&r.c, &cookie, probe_id, "box", None);
    let events = until_end(&mut socket, &job);
    assert_eq!(
        events.last().unwrap()["data"],
        json!({ "job": job, "status": "needs_password" })
    );
    assert_eq!(events[0]["data"]["step"], "connect");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty(), "the pin is gone");

    // The probe is still good.
    let wrong = "not-the-password";
    let job = start(&r.c, &cookie, probe_id, "box", Some(wrong));
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "AUTH_FAILED");
    assert_eq!(
        failed["error"]["message"],
        "Wrong password, or this account doesn't accept it."
    );
    assert!(failed["error"].get("log").is_none());
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());

    // Used up now.
    let body = add_body(probe_id, "box", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(resp.code(), "PROBE_EXPIRED");
    nowhere_on_disk(&r.c, wrong);
    assert_eq!(own_ssh_files(), before);
}

#[test]
fn the_password_puts_the_hubs_key_there_and_keeps_the_others() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let before = own_ssh_files();
    // The hub makes a key of its own for this account.
    std::fs::write(r.c.ssh_config.clone().unwrap(), "").unwrap();
    r.c.set_password(common::live::PASSWORD);
    r.c.restart();
    let cookie = sign_in(&r.c);
    sh_ok(
        &r.sshd,
        Account::Password,
        &format!(
            "mkdir -p ~/.ssh && chmod 700 ~/.ssh && echo '{OTHER_KEY}' > ~/.ssh/authorized_keys \
             && chmod 600 ~/.ssh/authorized_keys"
        ),
    );
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        Some(PASSWORD),
    );
    until_step(&mut socket, &job, "system");
    let keys = sh_ok(&r.sshd, Account::Password, "cat ~/.ssh/authorized_keys");
    assert!(keys.contains(OTHER_KEY), "{keys}");
    assert!(keys.contains(&hub_public_key(&r.c)), "{keys}");
    nowhere_on_disk(&r.c, PASSWORD);
    assert_eq!(own_ssh_files(), before);
}

#[test]
fn root_is_refused() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Root));
    assert_eq!(probed["keyWorks"], true);
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    let steps: Vec<&Value> = events.iter().map(|e| &e["data"]["step"]).collect();
    assert_eq!(steps[..2], [&json!("connect"), &json!("system")]);
    let failed = assert_failed(&events, "ROOT_USER");
    assert_eq!(
        failed["error"]["message"],
        "Alweice Hub doesn't run as root. Use another account."
    );
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    sh_ok(&r.sshd, Account::Root, "test ! -e /root/.alweice-hub");
}

#[test]
fn a_machine_gone_quiet_after_the_probe_is_timeout() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    r.sshd.disconnect_network();
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    assert_failed(&events, "TIMEOUT");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
}
