use serde_json::json;

use super::*;

#[test]
fn servers_known_to_load() {
    for good in [
        json!({"type": "http", "url": "https://x.example/mcp"}),
        json!({"url": "https://x.example/mcp"}),
        json!({"command": "npx", "args": ["-y", "server"], "env": {"A": "1"}}),
        json!({"type": "stdio", "command": "uvx", "args": ["server"]}),
        json!({"command": "bunx"}),
        json!({"command": "docker", "args": ["run", "-i", "server"]}),
    ] {
        assert!(known_to_load(&good), "{good}");
    }
    for bad in [
        json!({"type": "sse", "url": "https://x.example/sse"}),
        json!({"type": "http", "url": "https://x.example", "headers": {"A": "b"}}),
        json!({"url": "https://x.example", "headers": {"A": "b"}}),
        json!({"url": "https://x.example/${TOKEN}"}),
        json!({"command": "node", "args": ["server.js"]}),
        json!({"command": "/usr/bin/npx"}),
        json!({"command": "npx", "env": {"TOKEN": "${TOKEN}"}}),
        json!({"command": "npx", "args": ["${CLAUDE_PLUGIN_ROOT}/x"]}),
        json!({"type": "sse", "command": "npx"}),
        json!({}),
        json!("npx"),
    ] {
        assert!(!known_to_load(&bad), "{bad}");
    }
}

#[test]
fn an_id_is_split_at_the_last_at() {
    let split = |id: &str| {
        let (name, marketplace) = split_id(id);
        (name, marketplace.unwrap_or_default())
    };
    assert_eq!(split("demo@team"), ("demo".into(), "team".into()));
    assert_eq!(split("a@b@team"), ("a@b".into(), "team".into()));
    assert_eq!(split("demo"), ("demo".into(), String::new()));
}
