//! Codex items as tool cards, from items Codex 0.149.1 sent (`tests/fixtures/codex/items/`) and
//! ones written here in the shapes 0.180.0 sends.

use std::path::Path;

use hub_agent_base::adapters::testing::{NOT_TEAM_CALLS, assert_team_card, team_calls};
use hub_agent_base::session::{
    MAX_OUTPUT_BYTES, PictureCall, PictureShown, SessionEvent, TodoEntry, TodoOp, TodoStatus,
    ToolDiff, ToolKind, ToolTodos, input_json,
};
use serde_json::{Value, json};

use super::{todos, tool_call, tool_result};

/// The working folder the fixtures' paths are under.
fn cwd() -> &'static Path {
    Path::new("C:\\work\\proj")
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex/items")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// What a call event says: kind, title, target, input, diff, picture.
type Call = (
    Option<ToolKind>,
    String,
    Option<String>,
    Option<String>,
    Option<ToolDiff>,
    Option<PictureCall>,
);

fn call(item: &Value) -> Call {
    match tool_call(item, cwd()) {
        Some(SessionEvent::ToolCall {
            kind,
            title,
            target,
            input,
            diff,
            picture,
            todos: None,
            truncated: false,
            ..
        }) => (kind, title, target, input, diff, picture.map(|p| *p)),
        other => panic!("{other:?}"),
    }
}

/// What a result event says: ok, output, picture; panics when it repeats the call's details,
/// which only a web search's does.
fn result(item: &Value) -> (bool, Option<String>, Option<PictureShown>) {
    match tool_result(item, cwd()) {
        Some(SessionEvent::ToolResult {
            ok,
            output,
            picture,
            diff: None,
            title: None,
            kind: None,
            target: None,
            todos: None,
            truncated: false,
            ..
        }) => (ok, output, picture.map(|p| *p)),
        other => panic!("{other:?}"),
    }
}

fn s(text: &str) -> Option<String> {
    Some(text.to_string())
}

#[test]
fn command_cards() {
    let started = fixture("command_ok_started.json");
    assert_eq!(
        call(&started),
        (
            Some(ToolKind::Execute),
            "Run echo hi".to_string(),
            s("echo hi"),
            s("echo hi"),
            None,
            None
        )
    );
    match tool_call(&started, cwd()) {
        Some(SessionEvent::ToolCall { tool_call_id, .. }) => {
            assert_eq!(tool_call_id, "exec-fc06b21a-0256-43c1-80cd-0dff8742f426");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        result(&fixture("command_ok_completed.json")),
        (true, s("hi\r\n"), None)
    );

    assert_eq!(
        call(&fixture("command_failed_started.json")).1,
        "Run echo hi"
    );
    assert_eq!(
        result(&fixture("command_failed_completed.json")),
        (false, None, None)
    );
}

#[test]
fn file_change_cards() {
    assert_eq!(
        call(&fixture("file_add_started.json")),
        (
            Some(ToolKind::Edit),
            "Edit hello.txt".to_string(),
            s("hello.txt"),
            None,
            Some(ToolDiff {
                path: "C:\\work\\proj\\hello.txt".to_string(),
                old_text: None,
                new_text: "hello\n".to_string(),
            }),
            None
        )
    );
    assert_eq!(
        result(&fixture("file_add_completed.json")),
        (true, None, None)
    );

    let (kind, title, target, input, diff, _) = call(&fixture("file_update.json"));
    assert_eq!(
        (kind, title.as_str(), target.as_deref(), input),
        (
            Some(ToolKind::Edit),
            "Edit notes.txt",
            Some("notes.txt"),
            None
        )
    );
    assert_eq!(
        diff,
        Some(ToolDiff {
            path: "C:\\work\\proj\\notes.txt".to_string(),
            old_text: s("alpha\nbeta\ngamma\n"),
            new_text: "alpha\nBETA\ngamma\n".to_string(),
        })
    );
    assert_eq!(
        result(&fixture("file_update_completed.json")),
        (true, None, None)
    );

    assert_eq!(
        call(&fixture("file_move_delete.json")),
        (
            Some(ToolKind::Edit),
            "Edit 2 files".to_string(),
            s("b.txt"),
            s("old.txt"),
            None,
            None
        )
    );
    assert_eq!(
        result(&fixture("file_move_delete_completed.json")),
        (true, None, None)
    );

    // Outside the working folder: the path as Codex gave it.
    let declined = fixture("file_declined.json");
    let (kind, title, target, ..) = call(&declined);
    assert_eq!(
        (kind, title.as_str(), target.as_deref()),
        (
            Some(ToolKind::Edit),
            "Edit C:\\work\\proj-outside\\note.txt",
            Some("C:\\work\\proj-outside\\note.txt")
        )
    );
    assert_eq!(result(&declined), (false, None, None));
}

#[test]
fn single_delete_and_move() {
    let both = fixture("file_move_delete.json");
    let only = |index: usize| {
        let mut item = both.clone();
        let change = item["changes"][index].clone();
        item["changes"] = json!([change]);
        item
    };
    // Changed by hand: only the deletion of file_move_delete.json.
    assert_eq!(
        call(&only(1)),
        (
            Some(ToolKind::Delete),
            "Delete old.txt".to_string(),
            s("old.txt"),
            None,
            Some(ToolDiff {
                path: "C:\\work\\proj\\old.txt".to_string(),
                old_text: s("remove me\n"),
                new_text: String::new(),
            }),
            None
        )
    );
    // Changed by hand: only the move of file_move_delete.json.
    assert_eq!(
        call(&only(0)),
        (
            Some(ToolKind::Move),
            "Move b.txt → c.txt".to_string(),
            s("b.txt"),
            None,
            None,
            None
        )
    );
}

#[test]
fn mcp_cards() {
    let started = fixture("mcp_started.json");
    assert_eq!(
        call(&started),
        (
            Some(ToolKind::Other),
            "hub: hub_echo".to_string(),
            s("hub_echo"),
            input_json(&started["arguments"]),
            None,
            None
        )
    );
    assert_eq!(
        result(&fixture("mcp_completed.json")),
        (true, s("echo: hi"), None)
    );

    assert_eq!(
        call(&fixture("render_html_started.json")),
        (
            Some(ToolKind::Picture),
            "index.html".to_string(),
            s("index.html"),
            None,
            None,
            Some(PictureCall {
                path: "index.html".to_string(),
                title: None,
            })
        )
    );
    let completed = fixture("render_html_completed.json");
    assert_eq!(
        result(&completed),
        (true, s("render_html ok: {\"path\": \"index.html\"}"), None)
    );
    // Changed by hand: the tool's sentence for a picture it showed.
    let mut shown = completed.clone();
    let sentence = "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e.";
    shown["result"]["content"][0]["text"] = json!(sentence);
    assert_eq!(
        result(&shown),
        (
            true,
            s(sentence),
            Some(PictureShown {
                id: "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e".to_string()
            })
        )
    );
}

#[test]
fn agent_and_search_cards() {
    assert_eq!(
        call(&fixture("subagent_started.json")),
        (
            Some(ToolKind::Agent),
            "Start subagent /root/compute_sum".to_string(),
            s("/root/compute_sum"),
            None,
            None,
            None
        )
    );
    assert_eq!(
        result(&fixture("subagent_completed.json")),
        (true, None, None)
    );
    assert_eq!(
        call(&fixture("wait_started.json")),
        (
            Some(ToolKind::Agent),
            "Wait for subagents".to_string(),
            None,
            None,
            None,
            None
        )
    );
    assert_eq!(result(&fixture("wait_completed.json")), (true, None, None));
    // Written by hand.
    let search = json!({"type": "webSearch", "id": "ws1", "query": "rust tokio select"});
    assert_eq!(
        call(&search),
        (
            Some(ToolKind::WebSearch),
            "Search rust tokio select".to_string(),
            s("rust tokio select"),
            None,
            None,
            None
        )
    );
}

#[test]
fn finished_subagent_has_no_card() {
    let activity = |kind: &str| {
        let mut item = fixture("subagent_completed.json");
        item["kind"] = json!(kind);
        item
    };
    // Changed by hand: the kind.
    let completed = activity("completed");
    assert_eq!(tool_call(&completed, cwd()), None);
    assert_eq!(tool_result(&completed, cwd()), None);

    let started = activity("started");
    assert_eq!(call(&started).1, "Start subagent /root/compute_sum");
    assert_eq!(result(&started), (true, None, None));
    // Changed by hand: the kind. Neither was recorded.
    for kind in ["interacted", "interrupted"] {
        let other = activity(kind);
        let (tool, title, ..) = call(&other);
        assert_eq!(
            (tool, title.as_str()),
            (Some(ToolKind::Other), "subAgentActivity"),
            "{kind}"
        );
        assert_eq!(result(&other), (true, None, None), "{kind}");
    }
}

#[test]
fn finished_search_names_its_card() {
    // Written by hand.
    let search = |query: &str| json!({"type": "webSearch", "id": "ws1", "query": query});
    let names = |item: &Value| match tool_result(item, cwd()) {
        Some(SessionEvent::ToolResult {
            ok: true,
            title,
            target,
            kind: None,
            output: None,
            ..
        }) => (title, target),
        other => panic!("{other:?}"),
    };
    let named = search("rust tokio select");
    let (_, title, target, ..) = call(&named);
    assert_eq!(title, "Search rust tokio select");
    assert_eq!(names(&named), (Some(title), target));

    let unnamed = search("");
    let (_, title, target, ..) = call(&unnamed);
    assert_eq!((title.as_str(), target), ("Search ", None));
    assert_eq!(names(&unnamed), (None, None));
}

#[test]
fn other_and_non_cards() {
    // Written by hand: kinds of items that were not recorded.
    let dynamic = json!({"type": "dynamicToolCall", "id": "d1", "tool": "x", "arguments": {}, "status": "inProgress"});
    assert_eq!(
        call(&dynamic),
        (
            Some(ToolKind::Other),
            "dynamicToolCall".to_string(),
            None,
            input_json(
                &json!({"type": "dynamicToolCall", "tool": "x", "arguments": {}, "status": "inProgress"})
            ),
            None,
            None
        )
    );
    let new = json!({"type": "somethingNew", "id": "n1", "a": 1});
    assert_eq!(
        call(&new),
        (
            Some(ToolKind::Other),
            "somethingNew".to_string(),
            None,
            input_json(&json!({"type": "somethingNew", "a": 1})),
            None,
            None
        )
    );
    assert_eq!(result(&new), (true, None, None));

    for item_type in [
        "userMessage",
        "agentMessage",
        "reasoning",
        "contextCompaction",
        "plan",
        "usageLimitExceeded",
    ] {
        let item = json!({"type": item_type, "id": "m1", "text": "x"});
        assert_eq!(tool_call(&item, cwd()), None, "{item_type}");
        assert_eq!(tool_result(&item, cwd()), None, "{item_type}");
    }
}

#[test]
fn long_output_is_cut() {
    let mut item = fixture("command_ok_completed.json");
    item["aggregatedOutput"] = json!("x".repeat(40000));
    match tool_result(&item, cwd()) {
        Some(SessionEvent::ToolResult {
            output: Some(output),
            truncated: true,
            ..
        }) => assert!(output.len() <= MAX_OUTPUT_BYTES),
        other => panic!("{other:?}"),
    }
}

#[test]
fn todos_map_statuses() {
    // The first three are the plan Codex 0.149.1 sent (`turn/plan/updated`); the rest are
    // written by hand.
    let steps: Vec<(String, String)> = [
        ("echo a", "inProgress"),
        ("echo b", "pending"),
        ("echo c", "pending"),
        ("d", "in_progress"),
        ("e", "completed"),
        ("f", "weird"),
    ]
    .iter()
    .map(|(step, status)| (step.to_string(), status.to_string()))
    .collect();
    let entry = |text: &str, status| TodoEntry {
        id: None,
        text: s(text),
        status,
    };
    assert_eq!(
        todos(&steps),
        ToolTodos {
            op: TodoOp::Replace,
            items: vec![
                entry("echo a", Some(TodoStatus::InProgress)),
                entry("echo b", Some(TodoStatus::Pending)),
                entry("echo c", Some(TodoStatus::Pending)),
                entry("d", Some(TodoStatus::InProgress)),
                entry("e", Some(TodoStatus::Completed)),
                entry("f", None),
            ],
        }
    );
}

#[test]
fn team_cards() {
    // The recorded call of the Hub's picture tool, for other tools.
    let of = |name: &str, server: &str, tool: &str, arguments: &Value| {
        let mut item = fixture(name);
        item["server"] = json!(server);
        item["tool"] = json!(tool);
        item["arguments"] = arguments.clone();
        item
    };
    for (tool, arguments) in team_calls() {
        let started = of("render_html_started.json", "alweice-hub", tool, &arguments);
        let completed = of(
            "render_html_completed.json",
            "alweice-hub",
            tool,
            &arguments,
        );
        let events = [
            tool_call(&started, cwd()).unwrap(),
            tool_result(&completed, cwd()).unwrap(),
        ];
        assert_team_card(&events, tool, &arguments);
    }
    let arguments = json!({"worker": "01MB"});
    for (server, tool) in NOT_TEAM_CALLS {
        let started = of("render_html_started.json", server, tool, &arguments);
        assert_eq!(
            call(&started),
            (
                Some(ToolKind::Other),
                format!("{server}: {tool}"),
                s(tool),
                input_json(&arguments),
                None,
                None
            )
        );
    }
}

#[test]
fn a_long_team_input_is_cut_as_json() {
    let mut item = fixture("render_html_started.json");
    item["tool"] = json!("ask_user");
    item["arguments"] = json!({"worker": "01MB", "note": "a".repeat(60 * 1024)});
    let Some(SessionEvent::ToolCall {
        input: Some(input),
        truncated: true,
        ..
    }) = tool_call(&item, cwd())
    else {
        panic!("not cut");
    };
    let input: Value = serde_json::from_str(&input).unwrap();
    assert_eq!(input["worker"], "01MB");
}
