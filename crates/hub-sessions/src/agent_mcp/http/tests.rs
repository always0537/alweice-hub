use hub_base::testing::Resp;
use hub_live::testing::asker;

use super::*;
use crate::agent_mcp::LaunchTicket;
use crate::testing::alone::Alone;

/// probe/claude-http11.log lines 1-4 (Claude Code 2.1.345), the "msg" of each.
const CLAUDE_REQUESTS: &str = include_str!("../../../tests/fixtures/mcp/claude_requests.jsonl");

async fn launched() -> (Alone, LaunchTicket) {
    let alone = Alone::start().await;
    let asker = asker("S1", &alone.data());
    let ticket = alone
        .state
        .agent_mcp
        .prepare_launch(asker, None, None, false);
    let ticket = ticket.await;
    (alone, ticket)
}

async fn send(alone: &Alone, method: &str, ticket: &LaunchTicket, body: &str) -> Resp {
    let key = format!("Bearer {}", ticket.key);
    let headers = [("authorization", &*key)];
    let body = body.to_string();
    alone.app.req(method, MCP_PATH, &headers, body).await
}

async fn post(alone: &Alone, ticket: &LaunchTicket, body: &str) -> (u16, Value) {
    let answer = send(alone, "POST", ticket, body).await;
    assert_eq!(answer.all("content-type"), ["application/json"]);
    assert!(answer.all("mcp-session-id").is_empty());
    (answer.status, answer.json())
}

fn error_of(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

#[tokio::test]
async fn initialize_negotiates_the_version() {
    let (alone, ticket) = launched().await;
    let initialized = |id: u64, version: &str| {
        json!({"jsonrpc": "2.0", "id": id, "result": {
            "protocolVersion": version,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "alweice-hub", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Tools of Alweice Hub. When to use them without being asked is in the Alweice Hub guide in your instructions; how to use each one is in its description.",
        }})
    };
    let claude_initialize = CLAUDE_REQUESTS.lines().nth(1).unwrap();
    let answer = post(&alone, &ticket, claude_initialize).await;
    assert_eq!(answer, (200, initialized(0, "2025-11-25")));

    for (asked, answered) in [
        (Some("2025-06-18"), "2025-06-18"),
        (Some("2025-03-26"), "2025-03-26"),
        (Some("2099-01-01"), "2025-11-25"),
        (None, "2025-11-25"),
    ] {
        let mut params = json!({"capabilities": {}});
        if let Some(version) = asked {
            params["protocolVersion"] = json!(version);
        }
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": "initialize", "params": params});
        let answer = post(&alone, &ticket, &body.to_string()).await;
        assert_eq!(answer, (200, initialized(7, answered)), "{asked:?}");
    }
}

#[tokio::test]
async fn ping_and_unknown_methods() {
    let (alone, ticket) = launched().await;
    let ping = r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#;
    let answer = post(&alone, &ticket, ping).await;
    let pong = json!({"jsonrpc": "2.0", "id": "p", "result": {}});
    assert_eq!(answer, (200, pong));

    let unknown = r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#;
    let answer = post(&alone, &ticket, unknown).await;
    let not_found = error_of(json!(4), -32601, "Method not found");
    assert_eq!(answer, (200, not_found));
}

#[tokio::test]
async fn bad_bodies_are_refused() {
    let (alone, ticket) = launched().await;
    let answer = post(&alone, &ticket, "{not json").await;
    let parse_error = error_of(Value::Null, -32700, "Parse error");
    assert_eq!(answer, (400, parse_error));

    for body in [
        "[]",
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
        r#""x""#,
        r#"{"jsonrpc":"2.0"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
    ] {
        let answer = post(&alone, &ticket, body).await;
        let invalid = error_of(Value::Null, -32600, "Invalid Request");
        assert_eq!(answer, (400, invalid), "{body}");
    }

    let call = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":3}}"#;
    let answer = post(&alone, &ticket, call).await;
    let invalid = error_of(json!(5), -32602, "Invalid params");
    assert_eq!(answer, (200, invalid));
}

#[tokio::test]
async fn only_post_is_answered() {
    let (alone, ticket) = launched().await;
    for method in ["GET", "DELETE", "OPTIONS"] {
        let answer = send(&alone, method, &ticket, "").await;
        assert_eq!(answer.status, 405, "{method}");
    }
}
