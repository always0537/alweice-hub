//! Reading Codex's records, on records Codex 0.149.1 wrote (`tests/fixtures/codex/rollouts/`)
//! and hand-written lines.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{cmd_of, plans_of, read};
use crate::session::{
    DriverError, Item, MAX_OUTPUT_BYTES, TodoEntry, TodoOp, TodoStatus, ToolDiff, ToolKind,
    ToolPicture, ToolTodos, Trigger, truncate,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex/rollouts")
        .join(name)
}

fn cwd() -> &'static Path {
    Path::new("C:\\work\\proj")
}

fn read_fixture(name: &str) -> Vec<Item> {
    read(&fixture(name), cwd()).unwrap()
}

/// The payload of line `line` (from 1) of a fixture.
fn payload(name: &str, line: usize) -> Value {
    let text = std::fs::read_to_string(fixture(name)).unwrap();
    let line: Value = serde_json::from_str(text.lines().nth(line - 1).unwrap()).unwrap();
    line["payload"].clone()
}

/// The script of the `custom_tool_call` at `line`.
fn script(name: &str, line: usize) -> String {
    let payload = payload(name, line);
    assert_eq!(payload["type"], "custom_tool_call");
    payload["input"].as_str().unwrap().to_string()
}

/// The text of the `custom_tool_call_output` at `line`, its parts joined.
fn output(name: &str, line: usize) -> String {
    let payload = payload(name, line);
    assert_eq!(payload["type"], "custom_tool_call_output");
    match &payload["output"] {
        Value::String(text) => text.clone(),
        parts => parts
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["text"].as_str().unwrap())
            .collect(),
    }
}

/// Writes `lines` to a file in a new temporary folder.
fn written(lines: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    std::fs::write(&path, lines.join("\n")).unwrap();
    (dir, path)
}

fn user(text: &str) -> Item {
    Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn: false,
    }
}

fn assistant(text: &str, n: u32) -> Item {
    Item::Assistant {
        text: text.to_string(),
        message_id: Some(format!("m{n}")),
    }
}

fn interrupted() -> Item {
    Item::Notice {
        text: "Interrupted.".to_string(),
    }
}

fn compaction(trigger: Trigger) -> Item {
    Item::Compaction {
        trigger,
        state: None,
    }
}

fn tool(id: &str, title: &str, kind: ToolKind, ok: Option<bool>) -> Item {
    Item::Tool {
        title: title.to_string(),
        ok,
        tool_call_id: Some(id.to_string()),
        kind: Some(kind),
        target: None,
        input: None,
        output: None,
        diff: None,
        todos: None,
        picture: None,
        truncated: false,
    }
}

fn command(
    id: &str,
    command: &str,
    script: String,
    ok: Option<bool>,
    output: Option<String>,
) -> Item {
    let mut item = tool(id, &format!("Run {command}"), ToolKind::Execute, ok);
    if let Item::Tool {
        target,
        input,
        output: out,
        ..
    } = &mut item
    {
        *target = Some(command.to_string());
        *input = Some(script);
        *out = output;
    }
    item
}

fn todo_card(id: &str, statuses: [TodoStatus; 3]) -> Item {
    let mut item = tool(id, "Update to-dos", ToolKind::Todos, Some(true));
    if let Item::Tool { todos, .. } = &mut item {
        *todos = Some(ToolTodos {
            op: TodoOp::Replace,
            items: ["echo a", "echo b", "echo c"]
                .iter()
                .zip(statuses)
                .map(|(text, status)| TodoEntry {
                    id: None,
                    text: Some(text.to_string()),
                    status: Some(status),
                })
                .collect(),
        });
    }
    item
}

fn with(
    mut item: Item,
    set_target: Option<&str>,
    set_input: Option<&str>,
    set_output: Option<&str>,
    set_diff: Option<ToolDiff>,
) -> Item {
    if let Item::Tool {
        target,
        input,
        output,
        diff,
        ..
    } = &mut item
    {
        *target = set_target.map(str::to_string);
        *input = set_input.map(str::to_string);
        *output = set_output.map(str::to_string);
        *diff = set_diff;
    }
    item
}

#[test]
fn rollout_command_and_add() {
    let f = "turn_command.jsonl";
    assert_eq!(
        read_fixture(f),
        vec![
            user(
                "Run the shell command `echo hi`. Then create a file hello.txt in the current folder containing the single line `hello`. Then reply with just: done"
            ),
            assistant("I’ll run the command and create the file now.", 1),
            command(
                "call_4295da93305040718436d1153f7208eb",
                "echo hi",
                script(f, 13),
                Some(true),
                Some("Script completed\nWall time 12.9 seconds\nOutput:\n".to_string()),
            ),
            with(
                tool(
                    "exec-105601c0-d18d-425c-846f-066fde751ad4",
                    "Edit hello.txt",
                    ToolKind::Edit,
                    Some(true),
                ),
                Some("hello.txt"),
                None,
                None,
                Some(ToolDiff {
                    path: "C:\\work\\proj\\hello.txt".to_string(),
                    old_text: None,
                    new_text: "hello\n".to_string(),
                }),
            ),
            assistant("done", 2),
        ]
    );
}

#[test]
fn rollout_interrupted_turn() {
    let f = "interrupt.jsonl";
    assert_eq!(
        read_fixture(f),
        vec![
            user(
                "Run the shell command `ping -n 30 127.0.0.1` and wait for it to finish, then reply with the packet loss line."
            ),
            assistant(
                "I’ll run the ping to completion and return only its packet-loss summary.",
                1
            ),
            command(
                "call_97bbec0f0868411ba47154380f2f1f10",
                "ping -n 30 127.0.0.1",
                script(f, 13),
                Some(false),
                Some("aborted by user after 6.2s".to_string()),
            ),
            interrupted(),
            user(
                "In one short line: what happened to the ping command from the previous turn? Do not run any commands."
            ),
            assistant(
                "The ping command was aborted by you after 6.2 seconds, before it finished.",
                2
            ),
        ]
    );
}

#[test]
fn rollout_manual_and_auto_compaction() {
    let f = "compact.jsonl";
    let filler = payload(f, 38)["message"].as_str().unwrap().to_string();
    // The command printed more than a card keeps.
    let (printed, cut) = truncate(&output(f, 24), MAX_OUTPUT_BYTES);
    assert!(cut);
    let mut long_command = command(
        "call_0d9b110e8c514790b8225dda73bc4ed3",
        "1..1500 | ForEach-Object { \"line $_ alpha beta gamma delta\" }",
        script(f, 23),
        Some(true),
        Some(printed),
    );
    if let Item::Tool { truncated, .. } = &mut long_command {
        *truncated = true;
    }
    assert_eq!(
        read_fixture(f),
        vec![
            user("Reply with just: ok"),
            assistant("ok", 1),
            user(
                "Run this PowerShell command once and then reply with just the last line it printed: 1..1500 | ForEach-Object { \"line $_ alpha beta gamma delta\" }"
            ),
            assistant(
                "I’m running the command once and will return only its final output line.",
                2
            ),
            long_command,
            compaction(Trigger::Auto),
            assistant("line 1500 alpha beta gamma delta", 3),
            user(&filler),
            assistant("ok2", 4),
            compaction(Trigger::Manual),
        ]
    );
}

#[test]
fn rollout_edits() {
    assert_eq!(
        read_fixture("edit.jsonl"),
        vec![
            user(
                "In notes.txt change the line `beta` to `BETA` using your apply_patch tool (do not read the file first, do not use the shell). Reply with just: done"
            ),
            with(
                tool(
                    "exec-39fcd0e8-5164-4fa4-b9e1-ecdf19bd5d86",
                    "Edit notes.txt",
                    ToolKind::Edit,
                    Some(true),
                ),
                Some("notes.txt"),
                None,
                None,
                Some(ToolDiff {
                    path: "C:\\work\\proj\\notes.txt".to_string(),
                    old_text: Some("alpha\nbeta\ngamma\n".to_string()),
                    new_text: "alpha\nBETA\ngamma\n".to_string(),
                }),
            ),
            assistant("done", 1),
            user(
                "Using one apply_patch call (no shell): delete old.txt, and move b.txt to c.txt keeping its content `move me`. Reply with just: done"
            ),
            // The record's changes are keyed by path and come back in key order.
            with(
                tool(
                    "exec-a10afe60-4749-4df8-8eae-17210df22c01",
                    "Edit 2 files",
                    ToolKind::Edit,
                    Some(true),
                ),
                Some("b.txt"),
                Some("old.txt"),
                None,
                None,
            ),
            assistant("done", 2),
        ]
    );
}

#[test]
fn rollout_update_plan_becomes_todos() {
    use TodoStatus::{Completed, InProgress, Pending};
    let f = "todos.jsonl";
    let echo = |id: &str, letter: &str, call: usize| {
        command(
            id,
            &format!("echo {letter}"),
            script(f, call),
            Some(true),
            Some(output(f, call + 1)),
        )
    };
    assert_eq!(
        read_fixture(f),
        vec![
            user(
                "First create a 3-item todo list with your planning tool (update_plan): echo a, echo b, echo c. Then run each command as a separate shell command, marking each todo complete in the plan as you go. Reply with just: done"
            ),
            assistant(
                "I’ll execute the three commands separately and update the plan after each one.",
                1
            ),
            todo_card(
                "call_c562b707c7e547abaf66ee3c62c8dcc2#todo1",
                [InProgress, Pending, Pending]
            ),
            echo("call_96b605d799144a86912cb35f08f3633e", "a", 16),
            todo_card(
                "call_06b3b247160741a39837fdaacb85d771#todo1",
                [Completed, InProgress, Pending]
            ),
            echo("call_2456ddeabca342fa84497a56bd42eccb", "b", 22),
            todo_card(
                "call_93c9685066d449149841404c8222694b#todo1",
                [Completed, Completed, InProgress]
            ),
            echo("call_3032e542f68740bebdcd9b6150979b1e", "c", 28),
            todo_card(
                "call_5d9784c01a91431dacca49c6cee04a3e#todo1",
                [Completed, Completed, Completed]
            ),
            assistant("done", 2),
        ]
    );
    assert_eq!(
        output(f, 17),
        "Script completed\nWall time 0.2 seconds\nOutput:\na\r\n"
    );
}

fn picture_tool(id: Option<&str>) -> Item {
    let mut item = with(
        tool(
            "exec-3ee5c029-f10f-4ca5-aff7-f2c19b7767ed",
            "index.html",
            ToolKind::Picture,
            Some(true),
        ),
        Some("index.html"),
        None,
        None,
        None,
    );
    if let Item::Tool {
        picture, output, ..
    } = &mut item
    {
        *picture = Some(Box::new(ToolPicture {
            id: id.map(str::to_string),
            path: "index.html".to_string(),
            title: None,
        }));
        *output = Some(match id {
            Some(id) => format!("Shown in the conversation as picture {id}."),
            None => "render_html ok: {\"path\": \"index.html\"}".to_string(),
        });
    }
    item
}

fn mcp_items(picture: Item) -> Vec<Item> {
    vec![
        user(
            "Call the render_html tool with path \"index.html\" and reply with exactly what it returned.",
        ),
        picture,
        assistant("render_html ok: {\"path\": \"index.html\"}", 1),
        user("Call the list_drafts tool and reply with exactly what it returned."),
        with(
            tool(
                "exec-b5e84062-15c4-4fb2-b76c-69afd55d4f6f",
                "alweice-hub: list_drafts",
                ToolKind::Other,
                Some(true),
            ),
            Some("list_drafts"),
            Some("{}"),
            Some("list_drafts ok: {}"),
            None,
        ),
        assistant("list_drafts ok: {}", 2),
    ]
}

#[test]
fn rollout_mcp_calls() {
    assert_eq!(read_fixture("mcp.jsonl"), mcp_items(picture_tool(None)));

    // The same record, with the picture tool answering as the Hub's does.
    let id = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";
    let text = std::fs::read_to_string(fixture("mcp.jsonl")).unwrap();
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let mut value: Value = serde_json::from_str(line).unwrap();
            if value["payload"]["type"] == "mcp_tool_call_end"
                && value["payload"]["invocation"]["tool"] == "render_html"
            {
                value["payload"]["result"]["Ok"]["content"][0]["text"] =
                    json!(format!("Shown in the conversation as picture {id}."));
            }
            value.to_string()
        })
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (_dir, path) = written(&lines);
    assert_eq!(
        read(&path, cwd()).unwrap(),
        mcp_items(picture_tool(Some(id)))
    );
}

#[test]
fn rollout_subagent_card() {
    let started = |id: &str, path: &str| {
        with(
            tool(
                id,
                &format!("Start subagent {path}"),
                ToolKind::Agent,
                Some(true),
            ),
            Some(path),
            None,
            None,
            None,
        )
    };
    assert_eq!(
        read_fixture("subagent.jsonl"),
        vec![
            user(
                "Use a subagent to compute 2+2 and report its answer. Reply with just the number."
            ),
            started("call_90b62371e43d4d29ae951e5f311824e2", "/root/compute_sum"),
            assistant("4", 1),
            user(
                "Spawn a subagent and tell it to run the shell command `ping -n 20 127.0.0.1` and wait for it to finish. Do NOT wait for the subagent and do not check on it; as soon as it is spawned, reply with just: spawned"
            ),
            started("call_ee274806e77a4a76b3736e9e8b9b150c", "/root/run_ping"),
            assistant("spawned", 2),
        ]
    );
}

#[test]
fn rollout_command_without_output() {
    let script = "const r = await tools.exec_command({cmd:\"sleep 9\"});\ntext(r.output);\n";
    let call = json!({
        "timestamp": "2026-12-14T02:10:20.000Z",
        "type": "response_item",
        "payload": {"type": "custom_tool_call", "call_id": "call_1", "name": "exec", "input": script},
    })
    .to_string();
    let (_dir, path) = written(&[
        r#"{"timestamp":"2026-12-14T02:10:19.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}"#,
        &call,
    ]);
    assert_eq!(
        read(&path, cwd()).unwrap(),
        vec![command("call_1", "sleep 9", script.to_string(), None, None)]
    );
}

#[test]
fn cmd_of_script() {
    let cases = [
        (r#"{cmd:"echo hi"}"#, Some("echo hi")),
        (r#"{"cmd":"a b"}"#, Some("a b")),
        ("{cmd:`x`}", Some("x")),
        (r"{cmd:'it\'s'}", Some("it's")),
        (r#"{cmd: "C:\\x"}"#, Some("C:\\x")),
        (r#"{workdir:"w"}"#, None),
    ];
    for (args, expected) in cases {
        let script = format!("const r = await tools.exec_command({args});");
        assert_eq!(cmd_of(&script).as_deref(), expected, "{script}");
    }
    assert_eq!(cmd_of("const r = await tools.exec_command("), None);
    // The key's name inside a string is not the key; the first call's command is taken.
    assert_eq!(
        cmd_of(
            r#"tools.exec_command({note:"cmd: 'no'", cmd:"yes"}); tools.exec_command({cmd:"two"})"#
        )
        .as_deref(),
        Some("yes")
    );
    assert_eq!(cmd_of(r#"run({cmd:"x"})"#), None);
}

#[test]
fn plan_of_script() {
    let script =
        r#"tools.update_plan({plan:[{step:'a',status:"pending"},{step:"b", status:`completed`}]})"#;
    assert_eq!(
        plans_of(script),
        vec![vec![
            ("a".to_string(), "pending".to_string()),
            ("b".to_string(), "completed".to_string()),
        ]]
    );
    assert!(plans_of("tools.update_plan({plan:[]})").is_empty());
}

#[test]
fn rollout_skips_lines_it_cannot_read() {
    let (_dir, path) = written(&[
        r#"{"timestamp":"2026-12-14T02:10:19.000Z","type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}"#,
        r#"{"timestamp":"2026-12-14T02:10:19.100Z","type":"event_msg","payload":{"type":"user_message","message":"hi"}}"#,
        "not json at all",
        r#"{"timestamp":"2026-12-14T02:10:19.200Z","type":"something_new","payload":{"type":"agent_message","message":"no"}}"#,
        r#"{"timestamp":"2026-12-14T02:10:19.300Z","type":"event_msg","payload":{"type":"agent_message","message":"hello"}}"#,
        r#"{"timestamp":"2026-12-14T02:10:19.400Z","type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}"#,
        r#"{"timestamp":"2026-12-14T02:10:19.500Z","type":"event_msg","payload":{"type":"agent_mes"#,
    ]);
    assert_eq!(
        read(&path, cwd()).unwrap(),
        vec![user("hi"), assistant("hello", 1)]
    );
}

#[test]
fn missing_rollout_is_history_missing() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read(&dir.path().join("rollout-none.jsonl"), cwd()),
        Err(DriverError::HistoryMissing)
    );
    // A folder cannot be read as a record either.
    assert_eq!(read(dir.path(), cwd()), Err(DriverError::HistoryMissing));
}
