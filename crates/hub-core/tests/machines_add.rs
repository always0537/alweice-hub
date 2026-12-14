//! Adding a machine (PRD-33 C9): `POST /api/machines/probe` and `POST /api/machines`. The tests
//! that need a machine run against the sshd container (`common::machines`; needs
//! `HUB_TEST_SSHD_IMAGE`), those that put a hub on it on Linux only.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::{Rig, browser, free_port, rig, with_token};
use common::{TestCore, sign_in};
use hub_ssh::testing::{Account, Sshd};
use serde_json::{Value, json};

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
    let writes = [("POST", "/api/machines/probe", probe_body("u@h"))];
    for (method, path, body) in writes {
        let r = with_token(&c, method, path, Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (403, "BROWSER_ONLY".into()),
            "{method} {path}"
        );
    }
}
