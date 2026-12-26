//! `POST /mcp`, the agents' MCP endpoint: the key, the protocol, and the request checks.

mod common;

use common::{JSON, TestCore};
use serde_json::{Value, json};

const NOT_STARTED: &str = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"Not started by Alweice Hub for a running conversation."}}"#;

/// probe/claude-http11.log lines 1-4 (Claude Code 2.1.345), the "msg" of each.
const CLAUDE_REQUESTS: &str = include_str!("fixtures/mcp/claude_requests.jsonl");
/// probe/agy-http9.log lines 1-5 (agy 1.5.27), the "msg" of each.
const AGY_REQUESTS: &str = include_str!("fixtures/mcp/agy_requests.jsonl");

fn post(core: &TestCore, key: &str, body: &str) -> common::Resp {
    let auth = format!("Bearer {key}");
    core.req(
        "POST",
        "/mcp",
        &[("Authorization", &auth), JSON],
        Some(body),
    )
}

fn initialize_result(version: &str) -> Value {
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "alweice-hub", "version": env!("CARGO_PKG_VERSION")},
        "instructions": "Tools of Alweice Hub. When to use them without being asked is in the Alweice Hub guide in your instructions; how to use each one is in its description.",
    })
}

fn assert_not_started(r: &common::Resp, case: &str) {
    assert_eq!(r.status, 401, "{case}: {}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"), "{case}");
    assert_eq!(r.body, NOT_STARTED, "{case}");
}

#[test]
fn mcp_refuses_requests_without_a_live_key() {
    let core = TestCore::start(&[]);
    let mcp = core.agent_mcp();
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    let r = core.req("POST", "/mcp", &[JSON], Some(ping));
    assert_not_started(&r, "no key");
    assert_not_started(&post(&core, &"0".repeat(64), ping), "a wrong key");

    let ticket = mcp.prepare_launch("S1", &core.data_dir());
    let basic = format!("Basic {}", ticket.key);
    let r = core.req(
        "POST",
        "/mcp",
        &[("Authorization", &basic), JSON],
        Some(ping),
    );
    assert_not_started(&r, "Basic");
    // The key is checked before the body is read.
    assert_not_started(
        &post(&core, &"0".repeat(64), "{not json"),
        "a wrong key, a body that is not JSON",
    );
    assert_eq!(post(&core, &ticket.key, ping).status, 200);

    // A new launch of the same conversation replaces the key.
    let newer = mcp.prepare_launch("S1", &core.data_dir());
    assert_not_started(&post(&core, &ticket.key, ping), "a replaced key");
    assert_eq!(post(&core, &newer.key, ping).status, 200);
    // Dropping the older ticket leaves the newer key working.
    let replaced = ticket.key.clone();
    drop(ticket);
    assert_eq!(post(&core, &newer.key, ping).status, 200);
    assert_not_started(&post(&core, &replaced, ping), "a replaced key, dropped");

    let ended = newer.key.clone();
    drop(newer);
    assert_not_started(&post(&core, &ended, ping), "a dropped ticket's key");
}

#[test]
fn mcp_initialize_negotiates_the_version() {
    let core = TestCore::start(&[]);
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());

    let claude_initialize = CLAUDE_REQUESTS.lines().nth(1).unwrap();
    let r = post(&core, &ticket.key, claude_initialize);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"));
    assert_eq!(r.header("mcp-session-id"), None);
    assert_eq!(
        r.json(),
        json!({"jsonrpc": "2.0", "id": 0, "result": initialize_result("2025-11-25")})
    );

    for (asked, answered) in [
        (Some("2025-06-18"), "2025-06-18"),
        (Some("2025-03-26"), "2025-03-26"),
        (Some("2099-01-01"), "2025-11-25"),
        (None, "2025-11-25"),
    ] {
        let params = match asked {
            Some(v) => json!({"protocolVersion": v, "capabilities": {}}),
            None => json!({"capabilities": {}}),
        };
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": "initialize", "params": params});
        let r = post(&core, &ticket.key, &body.to_string());
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.header("mcp-session-id"), None);
        assert_eq!(
            r.json(),
            json!({"jsonrpc": "2.0", "id": 7, "result": initialize_result(answered)}),
            "{asked:?}"
        );
    }
}

#[test]
fn mcp_answers_what_claude_and_agy_send() {
    let core = TestCore::start(&[]);
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());

    for requests in [CLAUDE_REQUESTS, AGY_REQUESTS] {
        for line in requests.lines() {
            let sent: Value = serde_json::from_str(line).unwrap();
            let r = post(&core, &ticket.key, line);
            let method = sent["method"].as_str().unwrap();
            let Some(id) = sent.get("id") else {
                assert_eq!(r.status, 202, "{method}: {}", r.body);
                assert_eq!(r.body, "", "{method}");
                continue;
            };
            assert_eq!(r.status, 200, "{method}: {}", r.body);
            let answer = r.json();
            // The id comes back with its own type, string or number.
            assert_eq!(&answer["id"], id, "{method}");
            match method {
                "server/discover" => assert_eq!(answer["error"]["code"], -32601),
                "initialize" => assert_eq!(answer["result"], initialize_result("2025-11-25")),
                "tools/list" => {
                    // The tools themselves are checked in their own tests (`tests/pictures.rs`).
                    let tools = answer["result"]["tools"].as_array().unwrap();
                    let names: Vec<&str> =
                        tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
                    assert_eq!(names, ["render_html", "list_sessions", "send_message"]);
                }
                other => panic!("not in the fixtures: {other}"),
            }
        }
    }
}

#[test]
fn mcp_ping_and_unknown_methods() {
    let core = TestCore::start(&[]);
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());

    let r = post(
        &core,
        &ticket.key,
        r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), json!({"jsonrpc": "2.0", "id": "p", "result": {}}));

    let r = post(
        &core,
        &ticket.key,
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32601, "message": "Method not found"}})
    );
}

#[test]
fn mcp_refuses_bad_bodies() {
    let core = TestCore::start(&[]);
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());

    let r = post(&core, &ticket.key, "{not json");
    assert_eq!(r.status, 400);
    assert_eq!(
        r.json(),
        json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}})
    );

    for body in [
        "[]",
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
        r#""x""#,
        r#"{"jsonrpc":"2.0"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
    ] {
        let r = post(&core, &ticket.key, body);
        assert_eq!(r.status, 400, "{body}: {}", r.body);
        assert_eq!(
            r.json(),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "Invalid Request"}}),
            "{body}"
        );
    }

    let r = post(
        &core,
        &ticket.key,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":3}}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({"jsonrpc": "2.0", "id": 5, "error": {"code": -32602, "message": "Invalid params"}})
    );
}

#[test]
fn mcp_methods_and_guard() {
    let core = TestCore::start(&[("index.html", "<html>the web app</html>")]);
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());
    let auth = format!("Bearer {}", ticket.key);
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    for method in ["GET", "DELETE", "OPTIONS"] {
        let r = core.req(method, "/mcp", &[("Authorization", &auth)], None);
        assert_eq!(r.status, 405, "{method}: {}", r.body);
        assert!(!r.body.contains("the web app"), "{method}");
    }

    let r = core.req(
        "POST",
        "/mcp",
        &[("Host", "evil.example"), ("Authorization", &auth), JSON],
        Some(ping),
    );
    assert_eq!(r.status, 421);

    // No Origin check: a page has no key.
    let r = core.req(
        "POST",
        "/mcp",
        &[
            ("Origin", "https://evil.example"),
            ("Authorization", &auth),
            JSON,
        ],
        Some(ping),
    );
    assert_eq!(r.status, 200, "{}", r.body);

    // No Content-Type check: the body is always read as JSON.
    let r = core.req("POST", "/mcp", &[("Authorization", &auth)], Some(ping));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["result"], json!({}));
}

#[test]
fn mcp_key_is_not_an_api_token() {
    let core = TestCore::start(&[]);
    // Without a password a wrong Bearer gets 403 NO_PASSWORD instead.
    core.set_password("pw");
    let ticket = core.agent_mcp().prepare_launch("S1", &core.data_dir());
    let auth = format!("Bearer {}", ticket.key);
    let r = core.req("GET", "/api/sessions", &[("Authorization", &auth)], None);
    assert_eq!(r.status, 401, "{}", r.body);
}
