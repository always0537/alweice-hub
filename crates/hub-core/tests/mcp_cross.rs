//! `POST /mcp`, the agents' MCP endpoint, with the tools of the whole core and next to its web app.
//! The other tests of it are in hub-sessions.

mod common;

use common::{JSON, TestCore};
use serde_json::{Value, json};

/// probe/claude-http11.log lines 1-4 (Claude Code 2.1.345), the "msg" of each.
const CLAUDE_REQUESTS: &str =
    include_str!("../../hub-sessions/tests/fixtures/mcp/claude_requests.jsonl");
/// probe/agy-http9.log lines 1-5 (agy 1.5.27), the "msg" of each.
const AGY_REQUESTS: &str = include_str!("../../hub-sessions/tests/fixtures/mcp/agy_requests.jsonl");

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

#[test]
fn mcp_answers_what_claude_and_agy_send() {
    let core = TestCore::start(&[]);
    let ticket = core
        .agent_mcp()
        .prepare_launch("S1", &core.data_dir(), None);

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
                    // The tools themselves are checked in their own tests (`tests/pictures_cross.rs`).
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
fn mcp_methods_and_guard() {
    let core = TestCore::start(&[("index.html", "<html>the web app</html>")]);
    let ticket = core
        .agent_mcp()
        .prepare_launch("S1", &core.data_dir(), None);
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
