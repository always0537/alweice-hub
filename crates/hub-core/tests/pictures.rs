//! Pictures (PRD-24): `render_html` through `/mcp`.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::{Path, PathBuf};

use common::{JSON, Resp, TestCore};
use serde_json::{Value, json};

fn mcp(core: &TestCore, key: &str, body: &Value) -> Resp {
    let auth = format!("Bearer {key}");
    let r = core.req(
        "POST",
        "/mcp",
        &[("Authorization", &auth), JSON],
        Some(&body.to_string()),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r
}

fn call(core: &TestCore, key: &str, args: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "render_html", "arguments": args},
    });
    mcp(core, key, &body).json()["result"].clone()
}

/// A working folder for the conversations.
fn work(core: &TestCore) -> PathBuf {
    let work = core.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    work
}

fn drafts(core: &TestCore, session: &str) -> PathBuf {
    core.data_dir().join("drafts").join(session)
}

fn path_str(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

#[test]
fn render_html_through_mcp() {
    let core = TestCore::start(&[]);
    let work = work(&core);
    let t = core.agent_mcp().prepare_launch("S1", &work);
    assert_eq!(t.tools, vec!["render_html"]);
    assert_eq!(t.auto_allow, vec!["render_html"]);
    assert_eq!(t.extra_dirs, vec![drafts(&core, "S1")]);
    assert!(t.guide_text.contains("## Drawing pictures (render_html)"));

    let list = mcp(
        &core,
        &t.key,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    );
    assert_eq!(
        list.json()["result"],
        json!({"tools": [{
            "name": "render_html",
            "description": "Show a self-contained .html file as a picture in the Alweice Hub \
                conversation. Write the file in your drafts folder first (see the Alweice Hub \
                guide). The picture is saved when you call this; call again after changing the \
                file to show the new version.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path of the .html file to show"},
                    "title": {"type": "string", "description": "Short title shown above the picture"},
                },
                "required": ["path"],
            },
        }]})
    );

    let flow = drafts(&core, "S1").join("flow.html");
    std::fs::write(&flow, "<h1>Hi</h1>").unwrap();
    let result = call(
        &core,
        &t.key,
        json!({"path": path_str(&flow), "title": "Flow"}),
    );
    assert_eq!(result.get("isError"), None, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let id = text
        .strip_prefix("Shown in the conversation as picture ")
        .and_then(|t| t.strip_suffix('.'))
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(id.len(), 32);
    let (session, title): (String, String) = core
        .db()
        .query_row(
            "SELECT session, title FROM pictures WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((session.as_str(), title.as_str()), ("S1", "Flow"));

    let notes = drafts(&core, "S1").join("notes.txt");
    std::fs::write(&notes, "x").unwrap();
    let result = call(&core, &t.key, json!({"path": path_str(&notes)}));
    assert_eq!(
        result,
        json!({
            "content": [{"type": "text", "text": format!("Not an .html file: {}", path_str(&notes))}],
            "isError": true,
        })
    );
}

#[test]
fn a_failed_save_through_mcp() {
    let mut core = TestCore::start(&[]);
    core.picture_save_fail = true;
    core.restart();
    let work = work(&core);
    let t = core.agent_mcp().prepare_launch("S1", &work);
    let flow = drafts(&core, "S1").join("flow.html");
    std::fs::write(&flow, "<h1>Hi</h1>").unwrap();
    let result = call(&core, &t.key, json!({"path": path_str(&flow)}));
    assert_eq!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Alweice Hub could not save the picture: "),
        "{text}"
    );
    let n: i64 = core
        .db()
        .query_row("SELECT COUNT(*) FROM pictures", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
