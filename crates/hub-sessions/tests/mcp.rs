#![cfg(feature = "testing")]

mod common;

use common::{JSON, TestCore};

const NOT_STARTED: &str = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"Not started by Alweice Hub for a running conversation."}}"#;

fn post(core: &TestCore, key: &str, body: &str) -> common::Resp {
    let auth = format!("Bearer {key}");
    core.req(
        "POST",
        "/mcp",
        &[("Authorization", &auth), JSON],
        Some(body),
    )
}

fn assert_not_started(r: &common::Resp, case: &str) {
    assert_eq!(r.status, 401, "{case}: {}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"), "{case}");
    assert_eq!(r.body, NOT_STARTED, "{case}");
}

#[test]
fn mcp_refuses_requests_without_a_live_key() {
    let core = common::start();
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    let r = core.req("POST", "/mcp", &[JSON], Some(ping));
    assert_not_started(&r, "no key");
    assert_not_started(&post(&core, &"0".repeat(64), ping), "a wrong key");

    let ticket = common::launch(&core, "S1", &core.data_dir());
    let basic = format!("Basic {}", ticket.key);
    let r = core.req(
        "POST",
        "/mcp",
        &[("Authorization", &basic), JSON],
        Some(ping),
    );
    assert_not_started(&r, "Basic");
    assert_not_started(
        &post(&core, &"0".repeat(64), "{not json"),
        "a wrong key, a body that is not JSON",
    );
    assert_eq!(post(&core, &ticket.key, ping).status, 200);

    let newer = common::launch(&core, "S1", &core.data_dir());
    assert_not_started(&post(&core, &ticket.key, ping), "a replaced key");
    assert_eq!(post(&core, &newer.key, ping).status, 200);
    let replaced = ticket.key.clone();
    drop(ticket);
    assert_eq!(post(&core, &newer.key, ping).status, 200);
    assert_not_started(&post(&core, &replaced, ping), "a replaced key, dropped");

    let ended = newer.key.clone();
    drop(newer);
    assert_not_started(&post(&core, &ended, ping), "a dropped ticket's key");
}

#[test]
fn mcp_key_is_not_an_api_token() {
    let core = common::start();
    core.set_password("pw");
    let ticket = common::launch(&core, "S1", &core.data_dir());
    let auth = format!("Bearer {}", ticket.key);
    let r = core.req("GET", "/api/sessions", &[("Authorization", &auth)], None);
    assert_eq!(r.status, 401, "{}", r.body);
}
