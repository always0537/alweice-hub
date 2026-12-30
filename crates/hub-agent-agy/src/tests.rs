//! The agy adapter's ACP client and session reading, against fake `agy` CLIs.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::adapters::jsonrpc::{Header, MessageOrExit, RpcClient, RpcError, RpcMessage};
use hub_agent_base::adapters::rfc3339;
use hub_agent_base::adapters::testing::{
    AFTER_BUSY_MAIL, BUSY_MAIL, IDLE_MAIL, mail_prompt, picture_id, picture_line, team_prompts,
    user_items,
};
use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, Item, Renamed, SessionEvent, StdioProcess, TodoEntry,
    TodoOp, TodoStatus, ToolKind, ToolPicture, ToolTodos, input_json,
};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::Command;

use super::Agy;
use super::sessions::{self, ShortLived};

/// Strings for `CliScript`.
pub(super) fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// An ACP client on a fake CLI called `fake-acp` in `dir`.
fn acp_client(dir: &Path, script: &CliScript) -> (RpcClient, PathBuf) {
    let cli = write_recording_cli(dir, "fake-acp", script).unwrap();
    let process = StdioProcess::spawn(Command::new(&cli)).unwrap();
    (RpcClient::new(process, Header::Required), cli)
}

/// Ends the fake CLI (stdin closed, it exits) and returns the lines it read, parsed.
async fn sent_lines(mut client: RpcClient, cli: &Path) -> Vec<Value> {
    client.process().close_stdin();
    client.process().wait_exit().await;
    recorded(cli)
}

/// The lines the fake CLI at `cli` has read so far, parsed.
pub(super) fn recorded(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn acp_request_and_response() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![(
            "\"method\"".to_string(),
            lines(&[r#"{"jsonrpc":"2.0","id":{{id}},"result":{"ok":true}}"#]),
        )],
        ..CliScript::default()
    };
    let (mut client, cli) = acp_client(dir.path(), &script);

    let first = client
        .request("initialize", json!({"protocolVersion": 1}))
        .await
        .unwrap();
    assert_eq!(first, 1);
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Response {
            id: 1,
            result: Ok(json!({"ok": true}))
        })
    );
    let second = client.request("session/list", json!({})).await.unwrap();
    assert_eq!(second, 2);
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Response {
            id: 2,
            result: Ok(json!({"ok": true}))
        })
    );

    let sent = sent_lines(client, &cli).await;
    assert_eq!(
        sent,
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/list", "params": {}}),
        ]
    );
}

#[tokio::test]
async fn acp_message_then_exit() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#]),
        exit_code: 2,
        ..CliScript::default()
    };
    let (mut client, _cli) = acp_client(dir.path(), &script);
    // At the end of stdin it exits with 2.
    client.process().close_stdin();

    assert_eq!(
        client.next_message_or_exit().await,
        MessageOrExit::Message(RpcMessage::Response {
            id: 1,
            result: Ok(json!({"ok": true}))
        })
    );
    let MessageOrExit::Exited(info) = client.next_message_or_exit().await else {
        panic!("expected the exit");
    };
    assert_eq!(info.code, Some(2));
    assert_eq!(
        client.next_message_or_exit().await,
        MessageOrExit::Exited(info)
    );
}

#[tokio::test]
async fn acp_error_response() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![(
            "\"session/load\"".to_string(),
            lines(&[
                r#"{"jsonrpc":"2.0","id":{{id}},"error":{"code":-32002,"message":"not found"}}"#,
            ]),
        )],
        ..CliScript::default()
    };
    let (mut client, _cli) = acp_client(dir.path(), &script);

    let id = client.request("session/load", json!({})).await.unwrap();
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Response {
            id,
            result: Err(RpcError {
                code: -32002,
                message: "not found".to_string()
            })
        })
    );
}

#[tokio::test]
async fn acp_notifications_and_agent_requests() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"plan"}}}"#,
            r#"{"jsonrpc":"2.0","id":"x1","method":"fs/read_text_file","params":{}}"#,
        ]),
        ..CliScript::default()
    };
    let (mut client, cli) = acp_client(dir.path(), &script);

    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Notification {
            method: "session/update".to_string(),
            params: json!({"sessionId": "s1", "update": {"sessionUpdate": "plan"}}),
        })
    );
    let Some(RpcMessage::Request { id, method, params }) = client.next_message().await else {
        panic!("expected a request");
    };
    assert_eq!(id, json!("x1"));
    assert_eq!(method, "fs/read_text_file");
    assert_eq!(params, json!({}));

    client
        .respond_error(&id, -32601, "Method not found")
        .await
        .unwrap();
    client
        .respond(&json!(7), json!({"outcome": "x"}))
        .await
        .unwrap();
    client
        .notify("session/cancel", json!({"sessionId": "s1"}))
        .await
        .unwrap();

    let sent = sent_lines(client, &cli).await;
    assert_eq!(
        sent,
        vec![
            json!({"jsonrpc": "2.0", "id": "x1", "error": {"code": -32601, "message": "Method not found"}}),
            json!({"jsonrpc": "2.0", "id": 7, "result": {"outcome": "x"}}),
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}}),
        ]
    );
}

#[tokio::test]
async fn acp_skips_lines_it_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[
            "not json at all",
            r#"{"id":1,"result":{}}"#,
            r#"{"jsonrpc":"1.0","method":"session/update","params":{}}"#,
            r#"[1,2,3]"#,
            r#"{"jsonrpc":"2.0","id":"a","result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"message":"no code"}}"#,
            r#"{"jsonrpc":"2.0","method":5,"params":{}}"#,
            r#"{"jsonrpc":"2.0"}"#,
            r#"{"jsonrpc":"2.0","method":"next","params":{"n":1}}"#,
        ]),
        ..CliScript::default()
    };
    let (mut client, _cli) = acp_client(dir.path(), &script);

    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Notification {
            method: "next".to_string(),
            params: json!({"n": 1}),
        })
    );
}

/// A temporary home folder and an empty `bin/` that is the whole PATH.
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        Fake {
            _dir: dir,
            home,
            bin,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// Puts a fake `agy` in `bin/` that answers `initialize` as agy does, then by `replies`.
    fn agy(&self, replies: &[(&str, &[&str])]) -> PathBuf {
        let mut rules = vec![init_rule(INIT_RESULT)];
        rules.extend(replies.iter().map(|(on, out)| (on.to_string(), lines(out))));
        self.agy_with(rules)
    }

    /// Puts a fake `agy` in `bin/` that answers only by `rules`.
    fn agy_with(&self, rules: Vec<(String, Vec<String>)>) -> PathBuf {
        let script = CliScript {
            replies: rules,
            ..CliScript::default()
        };
        write_recording_cli(&self.bin, Agy.executable(), &script).unwrap()
    }
}

/// The `result` of agy 1.5.22's `initialize` response, shortened.
pub(super) const INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"close":{},"load":{},"list":{}}},"agentInfo":{"name":"Antigravity ACP Server","version":"1.5.27"},"authMethods":[]}"#;

/// A rule answering `initialize` with `result`.
pub(super) fn init_rule(result: &str) -> (String, Vec<String>) {
    (
        "\"initialize\"".to_string(),
        vec![format!(
            r#"{{"jsonrpc":"2.0","id":{{{{id}}}},"result":{result}}}"#
        )],
    )
}

/// A response to the request read, with `result`.
pub(super) fn reply(result: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{{{{id}}}},"result":{result}}}"#)
}

/// The methods of the requests in `sent`, in order.
fn methods(sent: &[Value]) -> Vec<&str> {
    sent.iter()
        .filter_map(|line| line["method"].as_str())
        .collect()
}

#[tokio::test]
async fn no_cli_is_cli_not_found() {
    let fake = Fake::new();
    assert_eq!(
        ShortLived::start(&fake.env()).await.err(),
        Some(DriverError::CliNotFound)
    );
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let driver = Agy.sessions();
    assert_eq!(
        driver.list_existing(ctx, &fake.home).await,
        Err(DriverError::CliNotFound)
    );
    assert_eq!(
        driver.history(ctx, S1, &fake.home).await,
        Err(DriverError::CliNotFound)
    );
}

#[tokio::test]
async fn runs_agy_acp_in_home() {
    let fake = Fake::new();
    std::fs::write(fake.home.join("home-marker"), "").unwrap();
    let cli = fake.agy(&[]);

    let agy = ShortLived::start(&fake.env()).await.unwrap();
    agy.end().await;

    let recording = read_recording(&cli).unwrap();
    assert_eq!(recording.args, vec!["acp".to_string()]);
    assert!(recording.cwd.join("home-marker").is_file());
    let sent = recorded(&cli);
    assert_eq!(methods(&sent), vec!["initialize"]);
    assert_eq!(sent[0]["params"]["protocolVersion"], json!(1));
    let capabilities = &sent[0]["params"]["clientCapabilities"];
    assert!(capabilities.is_object());
    assert!(capabilities.get("fs").is_none());
    assert!(capabilities.get("terminal").is_none());
}

#[tokio::test]
async fn initialize_without_protocol_version_is_protocol() {
    let fake = Fake::new();
    fake.agy_with(vec![init_rule(r#"{"agentCapabilities":{}}"#)]);
    assert_eq!(
        ShortLived::start(&fake.env()).await.err(),
        Some(DriverError::Protocol(
            "initialize response has no protocolVersion".to_string()
        ))
    );
}

/// Puts into `bin` an `agy` that does not read stdin: it prints `boom` to stderr (when
/// `boom`) and exits with `code` at once.
#[cfg(windows)]
pub(super) fn early_exit_agy(bin: &Path, boom: bool, code: i32) {
    // `>&2 echo boom`, not `echo boom 1>&2`: cmd prints the space before the redirection too.
    let say = if boom { ">&2 echo boom\r\n" } else { "" };
    let text = format!("@echo off\r\n{say}exit /b {code}\r\n");
    std::fs::write(bin.join(format!("{}.cmd", Agy.executable())), text).unwrap();
}

#[cfg(unix)]
pub(super) fn early_exit_agy(bin: &Path, boom: bool, code: i32) {
    use std::io::Write;
    use std::process::Stdio;
    let say = if boom { "echo boom >&2\n" } else { "" };
    let text = format!("#!/bin/sh\n{say}exit {code}\n");
    // Written by a `sh` of its own, never opened for writing in this process: a child another
    // test thread starts meanwhile would hold it open, and running it would fail (ETXTBSY).
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(bin.join(Agy.executable()))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(text.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[tokio::test]
async fn early_exit_is_spawn() {
    let fake = Fake::new();
    early_exit_agy(&fake.bin, true, 1);
    assert_eq!(
        ShortLived::start(&fake.env()).await.err(),
        Some(DriverError::Spawn("exit code 1: boom".to_string()))
    );

    let fake = Fake::new();
    early_exit_agy(&fake.bin, false, 0);
    assert_eq!(
        ShortLived::start(&fake.env()).await.err(),
        Some(DriverError::Spawn("exit code 0".to_string()))
    );
}

#[tokio::test]
async fn closes_stdin_after_the_result() {
    let fake = Fake::new();
    let cli = fake.agy(&[("\"session/list\"", &[&reply(r#"{"sessions":[]}"#)])]);

    let mut agy = ShortLived::start(&fake.env()).await.unwrap();
    let result = agy.request("session/list", json!({}), |_, _| {}).await;
    assert_eq!(result, Ok(Ok(json!({"sessions": []}))));
    let started = Instant::now();
    agy.end().await;

    // The fake exits only at the end of its stdin; killing it would take the full 3 seconds.
    assert!(started.elapsed() < Duration::from_secs(3));
    let pid = read_recording(&cli).unwrap().pid;
    assert!(!hub_platform::native().is_alive(pid));
    assert_eq!(methods(&recorded(&cli)), vec!["initialize", "session/list"]);
}

const S1: &str = "11111111-1111-4111-8111-111111111111";
const S2: &str = "22222222-2222-4222-8222-222222222222";
const S3: &str = "33333333-3333-4333-8333-333333333333";
const S4: &str = "44444444-4444-4444-8444-444444444444";
const S5: &str = "55555555-5555-4555-8555-555555555555";
const S6: &str = "66666666-6666-4666-8666-666666666666";

/// A working folder in the fake's temporary folder.
fn work_dir(fake: &Fake) -> PathBuf {
    let work = fake.home.parent().unwrap().join("work");
    std::fs::create_dir_all(work.join("sub")).unwrap();
    work
}

/// A `session/list` rule answering with these sessions.
fn list_rule(sessions: Value) -> (String, Vec<String>) {
    (
        "\"session/list\"".to_string(),
        vec![reply(&json!({ "sessions": sessions }).to_string())],
    )
}

/// `list_existing` against a fake `agy` whose `session/list` gives `sessions`.
async fn listed(fake: &Fake, cwd: &Path, sessions: Value) -> Vec<ExistingSession> {
    fake.agy_with(vec![init_rule(INIT_RESULT), list_rule(sessions)]);
    sessions::list_existing(&fake.env(), cwd).await.unwrap()
}

fn ids(sessions: &[ExistingSession]) -> Vec<&str> {
    sessions
        .iter()
        .map(|s| s.agent_session_id.as_str())
        .collect()
}

/// `path` as agy writes some folders on Windows: `/C:/Users/...`.
pub(super) fn slash_drive(path: &Path) -> String {
    format!("/{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn lists_only_that_folder() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let other = fake.home.clone();
    let mut sessions = vec![
        json!({"sessionId": S1, "cwd": work.to_string_lossy(), "title": "a", "updatedAt": "2026-12-08T03:04:05Z"}),
        json!({"sessionId": S2, "cwd": work.join("sub").to_string_lossy(), "title": "b"}),
        json!({"sessionId": S3, "cwd": other.to_string_lossy(), "title": "c"}),
    ];
    if cfg!(windows) {
        sessions.push(json!({"sessionId": S4, "cwd": slash_drive(&work), "title": "d"}));
    }

    let found = listed(&fake, &work, Value::Array(sessions)).await;

    if cfg!(windows) {
        assert_eq!(ids(&found), vec![S1, S4]);
    } else {
        assert_eq!(ids(&found), vec![S1]);
    }
}

#[tokio::test]
async fn same_folder_in_other_spellings() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let raw = work.to_string_lossy().to_string();
    let mut sessions = vec![json!({"sessionId": S1, "cwd": format!("{raw}/")})];
    let mut expected = vec![S1];
    if cfg!(windows) {
        sessions.push(json!({"sessionId": S2, "cwd": format!("{raw}\\")}));
        sessions.push(json!({"sessionId": S3, "cwd": raw.replace('\\', "/")}));
        sessions.push(json!({"sessionId": S4, "cwd": raw.to_uppercase()}));
        sessions.push(json!({"sessionId": S5, "cwd": raw.to_lowercase()}));
        expected.extend([S2, S3, S4, S5]);
    }

    let found = listed(&fake, &work, Value::Array(sessions.clone())).await;
    assert_eq!(ids(&found), expected);

    // The folder asked about spelled otherwise too.
    let asked = PathBuf::from(format!("{raw}/"));
    let found = listed(&fake, &asked, Value::Array(sessions)).await;
    assert_eq!(ids(&found), expected);
}

#[tokio::test]
async fn listed_fields() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let cwd = work.to_string_lossy().to_string();
    let sessions = json!([
        {"sessionId": S1, "cwd": cwd, "title": "Zulu", "updatedAt": "2026-12-08T03:04:05Z"},
        {"sessionId": S2, "cwd": cwd, "title": null, "updatedAt": "2026-12-08T11:04:05+08:00"},
        {"sessionId": S3, "cwd": cwd, "updatedAt": "2026-12-08T03:04:05.123Z"},
        {"sessionId": S4, "cwd": cwd, "title": "x", "updatedAt": "0001-01-01T00:00:00Z"},
        {"sessionId": S5, "cwd": cwd, "title": "y"},
        {"sessionId": S6, "cwd": cwd, "title": "z", "updatedAt": "yesterday"},
    ]);

    let found = listed(&fake, &work, sessions).await;

    let session = |id: &str, title: &str, updated_at: Option<i64>| ExistingSession {
        agent_session_id: id.to_string(),
        title: title.to_string(),
        updated_at,
    };
    assert_eq!(
        found,
        vec![
            session(S1, "Zulu", Some(1_796_699_045)),
            session(S2, "", Some(1_796_699_045)),
            session(S3, "", Some(1_796_699_045)),
            session(S4, "x", None),
            session(S5, "y", None),
            session(S6, "z", None),
        ]
    );
}

#[tokio::test]
async fn list_errors() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    fake.agy(&[(
        "\"session/list\"",
        &[r#"{"jsonrpc":"2.0","id":{{id}},"error":{"code":-32603,"message":"list failed"}}"#],
    )]);
    assert_eq!(
        sessions::list_existing(&fake.env(), &work).await,
        Err(DriverError::Protocol("list failed".to_string()))
    );

    for result in [r#"{"items":[]}"#, r#"{"sessions":{}}"#, r#"[]"#] {
        fake.agy(&[("\"session/list\"", &[&reply(result)])]);
        assert!(
            matches!(
                sessions::list_existing(&fake.env(), &work).await,
                Err(DriverError::Protocol(_))
            ),
            "{result}"
        );
    }
}

#[test]
fn rfc3339_parsing() {
    let cases = [
        ("2024-02-29T00:00:00Z", Some(1_709_164_800)),
        ("2026-01-01T00:30:00+01:00", Some(1_767_223_800)),
        ("2026-03-15T10:20:30-05:30", Some(1_773_589_830)),
        ("2026-03-15T10:20:30.999Z", Some(1_773_570_030)),
        ("2026-03-15T10:20:30z", Some(1_773_570_030)),
        ("2026-03-15 10:20:30Z", Some(1_773_570_030)),
        ("2026-03-15t10:20:30Z", Some(1_773_570_030)),
        ("1999-12-31T23:59:59Z", Some(946_684_799)),
        ("0001-01-01T00:00:00Z", Some(-62_135_596_800)),
        ("2023-02-29T00:00:00Z", None),
        ("2026-13-01T00:00:00Z", None),
        ("2026-03-15T24:00:00Z", None),
        ("2026-03-15T10:20:30", None),
        ("2026-03-15T10:20:30.Z", None),
        ("2026-03-15T10:20:30+0100", None),
        ("2026-03-15X10:20:30Z", None),
        ("2026-03-15T10:20:30Z ", None),
        ("", None),
    ];
    for (text, expected) in cases {
        assert_eq!(rfc3339::parse(text), expected, "{text}");
    }
}

/// A `session/update` of session `S1`, as `session/load` replays it.
fn update(update: Value) -> String {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": S1, "update": update}})
        .to_string()
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})
}

/// A replayed tool call, in the shape agy 1.5.22 replays it (paths and output replaced).
fn tool_call(id: &str, status: Option<&str>) -> Value {
    let mut call = json!({
        "sessionUpdate": "tool_call",
        "toolCallId": id,
        "name": "read_file",
        "args": {"Path": "/work/note.txt"},
        "kind": "read",
        "title": format!("File /work/{id}.txt"),
        "locations": [{"path": "/work/note.txt"}],
        "rawInput": {"Path": "/work/note.txt"},
        "rawOutput": "Showing lines 1-1 of 1\n1: hello",
        "content": [{"type": "content", "content": {"type": "text", "text": "1: hello"}}],
    });
    if let Some(status) = status {
        call["status"] = json!(status);
    }
    call
}

fn tool_update(id: &str, status: &str) -> Value {
    json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status})
}

/// The `result` of agy 1.5.22's `session/load` response, shortened.
const LOAD_RESULT: &str = r#"{"sessionId":"11111111-1111-4111-8111-111111111111","modes":{"currentModeId":"default","availableModes":[]},"configOptions":[]}"#;

/// The `session/list` entry of `S1` in `cwd`.
fn s1_entry(cwd: &Path) -> Value {
    json!({"sessionId": S1, "cwd": slash_drive(cwd), "title": "Read the file", "updatedAt": "2026-12-08T03:04:05Z"})
}

/// A fake `agy` whose `session/list` gives `entries` and whose `session/load` prints
/// `replay` and then `load_reply`.
fn history_agy(fake: &Fake, entries: Value, replay: &[String], load_reply: &str) -> PathBuf {
    let mut load: Vec<String> = replay.to_vec();
    load.push(load_reply.to_string());
    fake.agy_with(vec![
        init_rule(INIT_RESULT),
        list_rule(entries),
        ("\"session/load\"".to_string(), load),
    ])
}

fn user(text: &str) -> Item {
    Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn: false,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    }
}

fn assistant(text: &str, id: &str) -> Item {
    Item::Assistant {
        text: text.to_string(),
        message_id: Some(id.to_string()),
    }
}

fn tool(id: &str, ok: Option<bool>) -> Item {
    Item::plain_tool(format!("File /work/{id}.txt"), ok, Some(id.to_string()))
}

#[tokio::test]
async fn history_folds_the_replay() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let replay = [
        chunk("user_message_chunk", "Read the "),
        chunk("user_message_chunk", "file."),
        chunk("agent_thought_chunk", "Thinking it over."),
        chunk("agent_message_chunk", "Sure, "),
        chunk("agent_message_chunk", "reading."),
        tool_call("t1", None),
        tool_update("t1", "completed"),
        tool_call("t2", None),
        tool_update("t2", "failed"),
        tool_call("t3", None),
        tool_update("t3", "in_progress"),
        tool_call("t4", Some("completed")),
        tool_call("t5", Some("failed")),
        json!({"sessionUpdate": "plan", "entries": []}),
        json!({"sessionUpdate": "available_commands_update", "availableCommands": []}),
        json!({"sessionUpdate": "current_mode_update", "currentModeId": "default"}),
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "data": "AAAA", "mimeType": "image/png"}}),
    ]
    .map(update);
    history_agy(
        &fake,
        json!([s1_entry(&work)]),
        &replay,
        &reply(LOAD_RESULT),
    );

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert_eq!(
        plain_items(transcript.items),
        vec![
            user("Read the file."),
            assistant("Sure, reading.", "m1"),
            tool("t1", Some(true)),
            tool("t2", Some(false)),
            tool("t3", None),
            tool("t4", Some(true)),
            tool("t5", Some(false)),
        ]
    );
}

#[tokio::test]
async fn history_message_ids() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let mut with_id = chunk("agent_message_chunk", "Given.");
    with_id["messageId"] = json!("given-7");
    let replay = [
        chunk("agent_message_chunk", "First."),
        tool_call("t1", Some("completed")),
        chunk("agent_message_chunk", "Second."),
        with_id,
    ]
    .map(update);
    history_agy(&fake, json!([]), &replay, &reply(LOAD_RESULT));

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert_eq!(
        plain_items(transcript.items),
        vec![
            assistant("First.", "m1"),
            tool("t1", Some(true)),
            assistant("Second.", "m2"),
            assistant("Given.", "given-7"),
        ]
    );
}

#[tokio::test]
async fn history_takes_title_from_the_list() {
    let replay = [chunk("user_message_chunk", "Hi.")].map(update);
    let items = vec![user("Hi.")];

    // Listed before the load.
    let fake = Fake::new();
    let work = work_dir(&fake);
    let other = json!({"sessionId": S2, "cwd": slash_drive(&work), "title": "Other", "updatedAt": "2026-01-01T00:00:00Z"});
    let cli = history_agy(
        &fake,
        json!([other, s1_entry(&work)]),
        &replay,
        &reply(LOAD_RESULT),
    );
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert_eq!(transcript.items, items);
    assert_eq!(transcript.title.as_deref(), Some("Read the file"));
    assert!(!transcript.title_by_user);
    assert_eq!(transcript.updated_at, Some(1_796_699_045));
    let sent = methods_of(&cli);
    let list_at = sent.iter().position(|m| m == "session/list").unwrap();
    let load_at = sent.iter().position(|m| m == "session/load").unwrap();
    assert!(list_at < load_at);

    // Listed without a title or time.
    let fake = Fake::new();
    history_agy(
        &fake,
        json!([{"sessionId": S1, "cwd": slash_drive(&work)}]),
        &replay,
        &reply(LOAD_RESULT),
    );
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert_eq!(transcript.title.as_deref(), Some(""));
    assert!(!transcript.title_by_user);
    assert_eq!(transcript.updated_at, None);

    // Not listed.
    let fake = Fake::new();
    history_agy(&fake, json!([other]), &replay, &reply(LOAD_RESULT));
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert!(!transcript.title_by_user);
    assert_eq!((transcript.title, transcript.updated_at), (None, None));
    assert_eq!(transcript.items, items);

    // The list fails.
    let fake = Fake::new();
    let mut load = replay.to_vec();
    load.push(reply(LOAD_RESULT));
    fake.agy_with(vec![
        init_rule(INIT_RESULT),
        (
            "\"session/list\"".to_string(),
            lines(&[r#"{"jsonrpc":"2.0","id":{{id}},"error":{"code":-32603,"message":"no"}}"#]),
        ),
        ("\"session/load\"".to_string(), load),
    ]);
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert!(!transcript.title_by_user);
    assert_eq!((transcript.title, transcript.updated_at), (None, None));
    assert_eq!(transcript.items, items);
}

/// The methods of the requests the fake CLI at `cli` read, in order.
fn methods_of(cli: &Path) -> Vec<String> {
    methods(&recorded(cli))
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn history_requests_in_order() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let cli = history_agy(&fake, json!([s1_entry(&work)]), &[], &reply(LOAD_RESULT));

    sessions::history(&fake.env(), S1, &work).await.unwrap();

    let sent = recorded(&cli);
    assert_eq!(
        methods(&sent),
        vec![
            "initialize",
            "session/list",
            "session/load",
            "session/close"
        ]
    );
    assert_eq!(sent[1]["params"], json!({}));
    assert_eq!(
        sent[2]["params"],
        json!({"sessionId": S1, "cwd": work.to_string_lossy(), "mcpServers": []})
    );
    assert_eq!(sent[3]["params"], json!({"sessionId": S1}));
}

#[tokio::test]
async fn missing_session_is_history_missing() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    history_agy(
        &fake,
        json!([]),
        &[],
        r#"{"jsonrpc":"2.0","id":{{id}},"error":{"code":-32603,"message":"conversation not found"}}"#,
    );
    assert_eq!(
        sessions::history(&fake.env(), S1, &work).await,
        Err(DriverError::HistoryMissing)
    );
}

/// Every file under `dir`, with its content, sorted by path.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let content = std::fs::read(&path).unwrap();
                out.push((path, content));
            }
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn rename_is_not_supported_and_touches_nothing() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let record = fake.home.join(".gemini/antigravity/conversations/s1.pb");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, b"agy's own record").unwrap();
    let cli = fake.agy(&[]);
    let root = fake.home.parent().unwrap().to_path_buf();
    let before = files_under(&root);
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(
        Agy.sessions().rename(ctx, S1, &work, "x").await,
        Ok(Renamed::NotSupported)
    );
    assert_eq!(files_under(&root), before);
    assert!(read_recording(&cli).is_err(), "agy was run");
}

#[tokio::test]
async fn bad_id_starts_nothing() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let cli = fake.agy(&[]);
    assert_eq!(
        sessions::history(&fake.env(), "../x", &work).await,
        Err(DriverError::HistoryMissing)
    );
    assert!(read_recording(&cli).is_err());
}

#[tokio::test]
async fn history_refuses_agent_requests() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let request = r#"{"jsonrpc":"2.0","id":"x1","method":"fs/read_text_file","params":{"sessionId":"11111111-1111-4111-8111-111111111111","path":"/work/note.txt"}}"#;
    let replay = [
        request.to_string(),
        update(chunk("agent_message_chunk", "Done.")),
    ];
    let cli = history_agy(&fake, json!([]), &replay, &reply(LOAD_RESULT));

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert_eq!(transcript.items, vec![assistant("Done.", "m1")]);
    let refusal = recorded(&cli)
        .into_iter()
        .find(|line| line["id"] == json!("x1"))
        .expect("the request was answered");
    assert_eq!(refusal["error"]["code"], json!(-32601));
    assert!(refusal.get("result").is_none());
}

#[tokio::test]
async fn dropping_history_leaves_no_process() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    // `session/load` is never answered.
    let cli = fake.agy_with(vec![init_rule(INIT_RESULT), list_rule(json!([]))]);
    let env = fake.env();
    let mut history = Box::pin(sessions::history(&env, S1, &work));

    // Driven until the load is sent (PowerShell may take a while to start), then for 500 ms.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let polled = tokio::time::timeout(Duration::from_millis(50), &mut history).await;
        assert!(polled.is_err(), "history returned: {polled:?}");
        if read_recording(&cli).is_ok_and(|r| r.stdin.iter().any(|l| l.contains("session/load"))) {
            break;
        }
        assert!(Instant::now() < deadline, "session/load was never sent");
    }
    let polled = tokio::time::timeout(Duration::from_millis(500), &mut history).await;
    assert!(polled.is_err(), "history returned: {polled:?}");
    let pid = read_recording(&cli).unwrap().pid;
    drop(history);

    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.is_alive(pid) {
        assert!(Instant::now() < deadline, "pid {pid} is still alive");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `items` with every tool item's details (kind, target, input, output, diff) left out, for
/// the tests of what items the updates make; the details have tests of their own.
pub(super) fn plain_items(items: Vec<Item>) -> Vec<Item> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Tool {
                title,
                ok,
                tool_call_id,
                ..
            } => Item::plain_tool(title, ok, tool_call_id),
            other => other,
        })
        .collect()
}

#[tokio::test]
async fn replay_tool_details() {
    // agy 1.5.27's replay of a finished `run_command` (`load_replay.jsonl`, line 2).
    let fake = Fake::new();
    let work = work_dir(&fake);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/live/load_replay.jsonl");
    let quoted = serde_json::to_string(&work.to_string_lossy()).unwrap();
    let text = std::fs::read_to_string(path)
        .unwrap()
        .replace("__CWD__", &quoted[1..quoted.len() - 1]);
    let line: Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
    let call = line["params"]["update"].clone();
    assert_eq!(call["status"], "completed");
    let command = "Get-ChildItem -Force | Select-Object Name, Mode, Length";
    let input = serde_json::to_string_pretty(&call["rawInput"]).unwrap();
    let output = "Command exited with code 0.\n\nNo output from the command.";

    // One replayed call makes both events.
    let events = sessions::Updates::new(&work).events(&call);
    assert_eq!(
        events,
        [
            SessionEvent::ToolCall {
                tool_call_id: "call_18229806172836025430".into(),
                title: command.into(),
                kind: Some(ToolKind::Execute),
                target: Some(command.into()),
                input: Some(input.clone()),
                diff: None,
                todos: None,
                picture: None,
                truncated: false,
            },
            SessionEvent::ToolResult {
                tool_call_id: "call_18229806172836025430".into(),
                ok: true,
                output: Some(output.into()),
                diff: None,
                title: Some(command.into()),
                kind: Some(ToolKind::Execute),
                target: Some(command.into()),
                todos: None,
                picture: None,
                truncated: false,
            },
        ]
    );

    // Folded by the history: one whole tool item.
    history_agy(&fake, json!([]), &[update(call)], &reply(LOAD_RESULT));
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert_eq!(
        transcript.items,
        [Item::Tool {
            title: command.into(),
            ok: Some(true),
            tool_call_id: Some("call_18229806172836025430".into()),
            kind: Some(ToolKind::Execute),
            target: Some(command.into()),
            input: Some(input),
            output: Some(output.into()),
            diff: None,
            todos: None,
            picture: None,
            truncated: false,
        }]
    );
}

const STEPS_TITLE: &str = "Run update_steps";

/// An `update_steps` call with these `args`, in the shape agy 1.5.27 sends it (`rawInput` the
/// same as `args`).
fn steps_call_with(id: &str, args: Value) -> Value {
    json!({
        "sessionUpdate": "tool_call",
        "toolCallId": id,
        "name": "update_steps",
        "kind": "other",
        "title": STEPS_TITLE,
        "status": "in_progress",
        "args": args,
        "rawInput": args,
    })
}

/// An `update_steps` call with these `args.steps`.
fn steps_call(id: &str, steps: Value) -> Value {
    steps_call_with(id, json!({"steps": steps}))
}

/// agy's update of an `update_steps` call: it says `other` again.
fn steps_update(id: &str, status: &str) -> Value {
    json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": id,
        "name": "update_steps",
        "kind": "other",
        "title": STEPS_TITLE,
        "status": status,
    })
}

fn todo(text: &str, status: TodoStatus) -> TodoEntry {
    TodoEntry {
        id: None,
        text: Some(text.to_string()),
        status: Some(status),
    }
}

fn replace(items: Vec<TodoEntry>) -> Option<ToolTodos> {
    Some(ToolTodos {
        op: TodoOp::Replace,
        items,
    })
}

/// The `tool_call` event of an `update_steps` call (`call`) with this kind and list.
fn steps_event(call: &Value, kind: ToolKind, todos: Option<ToolTodos>) -> SessionEvent {
    SessionEvent::ToolCall {
        tool_call_id: call["toolCallId"].as_str().unwrap().into(),
        title: STEPS_TITLE.into(),
        kind: Some(kind),
        target: Some(STEPS_TITLE.into()),
        input: input_json(&call["rawInput"]),
        diff: None,
        todos,
        picture: None,
        truncated: false,
    }
}

/// The `tool_result` event of an `update_steps` call with this kind.
fn steps_result(id: &str, ok: bool, kind: ToolKind) -> SessionEvent {
    SessionEvent::ToolResult {
        tool_call_id: id.into(),
        ok,
        output: None,
        diff: None,
        title: Some(STEPS_TITLE.into()),
        kind: Some(kind),
        target: Some(STEPS_TITLE.into()),
        todos: None,
        picture: None,
        truncated: false,
    }
}

#[test]
fn update_steps_statuses() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let call = steps_call(
        "t1",
        json!([
            {"status": "pending", "title": "A"},
            {"status": "in_progress", "title": "B"},
            {"status": "done", "title": "C"},
            {"status": "completed", "title": "D"},
        ]),
    );
    let events = sessions::Updates::new(&work).events(&call);
    assert_eq!(
        events,
        [steps_event(
            &call,
            ToolKind::Todos,
            replace(vec![
                todo("A", TodoStatus::Pending),
                todo("B", TodoStatus::InProgress),
                todo("C", TodoStatus::Completed),
                todo("D", TodoStatus::Completed),
            ]),
        )]
    );
}

#[test]
fn update_steps_skip_bad_steps() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let call = steps_call(
        "t1",
        json!([
            {"status": "in_progress", "title": "  Build  "},
            {"status": "pending", "title": "   "},
            {"status": "cancelled", "title": "Ship"},
            {"status": "pending", "title": 7},
            "oops",
            {"status": "done", "title": "Test"},
        ]),
    );
    let events = sessions::Updates::new(&work).events(&call);
    assert_eq!(
        events,
        [steps_event(
            &call,
            ToolKind::Todos,
            replace(vec![
                todo("Build", TodoStatus::InProgress),
                todo("Test", TodoStatus::Completed),
            ]),
        )]
    );
}

#[test]
fn update_steps_without_steps_stay_plain() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let mut no_args = steps_call("t5", json!([]));
    no_args.as_object_mut().unwrap().remove("args");
    let calls = [
        steps_call("t1", json!({"title": "A", "status": "pending"})),
        steps_call("t2", json!("A")),
        steps_call_with("t3", json!({"other": []})),
        steps_call("t4", json!([{"status": "pending", "title": "  "}])),
        no_args,
        steps_call("t6", json!([])),
    ];
    for call in calls {
        let events = sessions::Updates::new(&work).events(&call);
        assert_eq!(
            events,
            [steps_event(&call, ToolKind::Other, None)],
            "{call}"
        );
    }
}

#[test]
fn update_steps_results_keep_the_kind() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let steps = json!([{"status": "in_progress", "title": "A"}]);
    let mut updates = sessions::Updates::new(&work);

    // To-do updates: their results say `todos`, whatever agy's update says.
    updates.events(&steps_call("t1", steps.clone()));
    assert_eq!(
        updates.events(&steps_update("t1", "completed")),
        [steps_result("t1", true, ToolKind::Todos)]
    );
    updates.events(&steps_call("t2", steps));
    assert_eq!(updates.events(&steps_update("t2", "in_progress")), []);
    assert_eq!(
        updates.events(&steps_update("t2", "failed")),
        [steps_result("t2", false, ToolKind::Todos)]
    );

    // A call that is not one: as before.
    updates.events(&steps_call("t3", json!("A")));
    assert_eq!(
        updates.events(&steps_update("t3", "completed")),
        [steps_result("t3", true, ToolKind::Other)]
    );
}

#[tokio::test]
async fn replay_update_steps() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let mut call = steps_call(
        "t1",
        json!([
            {"status": "done", "title": "A"},
            {"status": "in_progress", "title": "B"},
        ]),
    );
    call["status"] = json!("completed");
    let todos = replace(vec![
        todo("A", TodoStatus::Completed),
        todo("B", TodoStatus::InProgress),
    ]);

    // One replayed call makes both events.
    let events = sessions::Updates::replay(&work).events(&call);
    assert_eq!(
        events,
        [
            steps_event(&call, ToolKind::Todos, todos.clone()),
            steps_result("t1", true, ToolKind::Todos),
        ]
    );

    // Folded by the history: one whole to-do item, with the call's list.
    history_agy(
        &fake,
        json!([]),
        &[update(call.clone())],
        &reply(LOAD_RESULT),
    );
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    assert_eq!(
        transcript.items,
        [Item::Tool {
            title: STEPS_TITLE.into(),
            ok: Some(true),
            tool_call_id: Some("t1".into()),
            kind: Some(ToolKind::Todos),
            target: Some(STEPS_TITLE.into()),
            input: input_json(&call["rawInput"]),
            output: None,
            diff: None,
            todos,
            picture: None,
            truncated: false,
        }]
    );
}

#[test]
fn other_tools_ignore_steps() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let mut call = steps_call("t1", json!([{"status": "pending", "title": "A"}]));
    call["name"] = json!("write_file");
    call["kind"] = json!("edit");
    let mut updates = sessions::Updates::new(&work);
    assert_eq!(
        updates.events(&call),
        [steps_event(&call, ToolKind::Edit, None)]
    );
    assert_eq!(
        updates.events(&steps_update("t1", "completed")),
        [steps_result("t1", true, ToolKind::Other)]
    );
}

#[tokio::test]
async fn history_keeps_update_steps() {
    // The updates of the recorded turn (`turn_steps.jsonl`, agy 1.5.27) replayed by
    // `session/load`, after the user's message.
    let fake = Fake::new();
    let work = work_dir(&fake);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/live/turn_steps.jsonl");
    let quoted = serde_json::to_string(&work.to_string_lossy()).unwrap();
    let text = std::fs::read_to_string(path)
        .unwrap()
        .replace("__CWD__", &quoted[1..quoted.len() - 1]);
    let recorded: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["method"] == "session/update")
        .map(|line| line["params"]["update"].clone())
        .collect();
    let mut replay = vec![update(chunk("user_message_chunk", "Make the files."))];
    replay.extend(recorded.iter().cloned().map(update));
    history_agy(&fake, json!([]), &replay, &reply(LOAD_RESULT));

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    let list = |statuses: [TodoStatus; 3]| {
        replace(
            ["a", "b", "c"]
                .iter()
                .zip(statuses)
                .map(|(name, status)| todo(&format!("建立 {name}.txt"), status))
                .collect(),
        )
    };
    use TodoStatus::{Completed as C, InProgress as I, Pending as P};
    let lists = [
        list([I, P, P]),
        list([C, I, P]),
        list([C, C, I]),
        list([C, C, C]),
    ];
    let calls: Vec<&Value> = recorded
        .iter()
        .filter(|u| u["sessionUpdate"] == "tool_call" && u["name"] == "update_steps")
        .collect();
    assert_eq!(calls.len(), lists.len());
    let expected: Vec<Item> = calls
        .iter()
        .zip(lists)
        .map(|(call, todos)| Item::Tool {
            title: STEPS_TITLE.into(),
            ok: Some(true),
            tool_call_id: Some(call["toolCallId"].as_str().unwrap().into()),
            kind: Some(ToolKind::Todos),
            target: Some(STEPS_TITLE.into()),
            input: input_json(&call["rawInput"]),
            output: None,
            diff: None,
            todos,
            picture: None,
            truncated: false,
        })
        .collect();
    let tools: Vec<&Item> = transcript
        .items
        .iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(tools.len(), 7, "{tools:#?}");
    let steps: Vec<Item> = tools
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { title, .. } if title == STEPS_TITLE))
        .cloned()
        .collect();
    assert_eq!(steps, expected);
    assert_eq!(transcript.items[0], user("Make the files."));
}

#[tokio::test]
async fn history_replays_compact_as_a_message() {
    // probe/agy-replay.jsonl lines 4-9 (agy 1.5.27): the replay of a conversation compacted
    // with `/compact keep the greeting`, session id replaced. The replay cannot tell whether a
    // compaction went well, so `/compact` stays a message and no divider is drawn (PRD-21
    // decision 23).
    let fake = Fake::new();
    let work = work_dir(&fake);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/live/compact_replay.jsonl");
    let replay: Vec<String> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    history_agy(
        &fake,
        json!([s1_entry(&work)]),
        &replay,
        &reply(LOAD_RESULT),
    );

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert!(
        !transcript
            .items
            .iter()
            .any(|item| matches!(item, Item::Compaction { .. })),
        "{:#?}",
        transcript.items
    );
    assert_eq!(
        plain_items(transcript.items),
        vec![
            user("Reply with OK only. Filler follows: <FILLER>"),
            assistant("OK", "m1"),
            user("/compact keep the greeting"),
            assistant(
                "已完成對話壓縮，並保留先前的開場互動內容。接下來需要我協助什麼？",
                "m2"
            ),
        ]
    );
}

/// The picture an agy fixture asks for (`live/turn_picture.jsonl`, `live/picture_replay.jsonl`).
pub(super) const PICTURE_PATH: &str =
    "C:\\Users\\alway\\AppData\\Local\\Temp\\tmp.XYxSnBETMQ\\user-login-flow.html";
pub(super) const PICTURE_TITLE: &str = "使用者登入流程圖";
pub(super) const PICTURE_ID: &str = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";
pub(super) const PICTURE_REFUSED: &str = "Pictures cannot load anything from outside: https://cdn.example/x.js. Use /picture-lib/... or put it inline.";

/// The two picture tool items of agy 1.5.27's picture fixtures: the first failed, the second
/// showed the picture.
pub(super) fn agy_picture_items() -> [Item; 2] {
    let input = json!({
        "Arguments": {"path": PICTURE_PATH, "title": PICTURE_TITLE},
        "ServerName": "alweice-hub",
        "ToolName": "render_html"
    });
    let item = |id: &str, ok: bool, output: String, shown: Option<&str>| Item::Tool {
        title: PICTURE_TITLE.into(),
        ok: Some(ok),
        tool_call_id: Some(id.into()),
        kind: Some(ToolKind::Picture),
        target: Some(PICTURE_TITLE.into()),
        input: input_json(&input),
        output: Some(output),
        diff: None,
        todos: None,
        picture: Some(Box::new(ToolPicture {
            id: shown.map(Into::into),
            path: PICTURE_PATH.into(),
            title: Some(PICTURE_TITLE.into()),
        })),
        truncated: false,
    };
    [
        item(
            "call_1531491226780995126",
            false,
            PICTURE_REFUSED.into(),
            None,
        ),
        item(
            "call_16205888105525964463",
            true,
            format!("Shown in the conversation as picture {PICTURE_ID}."),
            Some(PICTURE_ID),
        ),
    ]
}

#[tokio::test]
async fn history_replays_picture_calls() {
    // probe/agy-probe10.jsonl lines 4-19 (agy 1.5.27), session id replaced: the failed call
    // replays as one `tool_call` with `status: "failed"`, the other as one with `"completed"`.
    let fake = Fake::new();
    let work = work_dir(&fake);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/live/picture_replay.jsonl");
    let replay: Vec<String> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    history_agy(
        &fake,
        json!([s1_entry(&work)]),
        &replay,
        &reply(LOAD_RESULT),
    );
    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
    let tools: Vec<Item> = transcript
        .items
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    let pictures: Vec<&Item> = tools
        .iter()
        .filter(|item| {
            matches!(
                item,
                Item::Tool {
                    picture: Some(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(pictures, agy_picture_items().iter().collect::<Vec<_>>());
    // The other tools of the replay have no picture, and no picture card is left over.
    assert!(tools.iter().all(|item| match item {
        Item::Tool { kind, picture, .. } => picture.is_some() == (*kind == Some(ToolKind::Picture)),
        _ => true,
    }));
}

#[tokio::test]
async fn history_shows_the_pictures_the_text_names() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let (one, two) = (picture_line("01"), picture_line("02"));
    let user = |text: &str| chunk("user_message_chunk", text);
    let replay = [
        user("look"),
        user(&format!("\n\n{one}\n{two}")),
        chunk("agent_message_chunk", "A cat."),
        user(&one),
        chunk("agent_message_chunk", "A dog."),
        // Read together: agy puts nothing between them.
        user("first"),
        user(&one),
        user(&format!("third\n\n{two}")),
        user("fourth"),
        chunk("agent_message_chunk", "Done."),
    ]
    .map(update);
    let mut entry = s1_entry(&work);
    entry["title"] = json!(format!("look {one} {two}"));
    history_agy(&fake, json!([entry]), &replay, &reply(LOAD_RESULT));

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert_eq!(transcript.title.as_deref(), Some("look"));
    let user = |text: &str, ids: &[&str]| {
        let pictures: Vec<String> = ids.iter().map(|n| picture_id(n)).collect();
        (text.to_string(), pictures)
    };
    let shown: Vec<_> = transcript
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::User { text, pictures, .. } => Some((text, pictures)),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [
            user("look", &["01", "02"]),
            user("", &["01"]),
            user("first", &[]),
            user("", &["01"]),
            user("third", &["02"]),
            user("fourth", &[]),
        ]
    );
}

#[tokio::test]
async fn history_tells_messages_with_files_apart() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    let picture = picture_line("01");
    let (one, two) = ("[File: C:\\w\\log [v2].txt]", "[File: /w/b.log]");
    let user = |text: &str| chunk("user_message_chunk", text);
    let answer = || chunk("agent_message_chunk", "Done.");
    let replay = [
        // The first has a file.
        user(&format!("look\n\n{one}")),
        user("and this"),
        answer(),
        // The second.
        user("look"),
        user(two),
        answer(),
        // Both, and one message in two chunks.
        user("look"),
        user(&format!("\n\n{one}\n{two}")),
        user(two),
        user(&format!("more\n\n{one}")),
        answer(),
        // A file and a picture.
        user(&format!("{one}\n\n{picture}")),
        user(&format!("{two}\n\n{picture}")),
        user("last"),
    ]
    .map(update);
    history_agy(
        &fake,
        json!([s1_entry(&work)]),
        &replay,
        &reply(LOAD_RESULT),
    );

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    let shown: Vec<_> = transcript
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::User { text, pictures, .. } => Some((text, pictures.len())),
            _ => None,
        })
        .collect();
    let user = |text: &str, pictures: usize| (text.to_string(), pictures);
    assert_eq!(
        shown,
        [
            user(&format!("look\n\n{one}"), 0),
            user("and this", 0),
            user("look", 0),
            user(two, 0),
            user(&format!("look\n\n{one}\n{two}"), 0),
            user(two, 0),
            user(&format!("more\n\n{one}"), 0),
            user(one, 1),
            user(two, 1),
            user("last", 0),
        ]
    );
}

#[tokio::test]
async fn history_shows_mail() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    // PRD-57 R1 and R2 (agy 1.6.4, 2026-12-26), de-identified.
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy/live/mail_replay.jsonl");
    let replay: Vec<String> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let whole = mail_prompt("Done?\nsecond");
    for (title, want) in [
        (whole.as_str(), "Done?"),
        (&whole.replace('\n', " "), "Done? second"),
        (&whole[..200], ""),
    ] {
        let mut entry = s1_entry(&work);
        entry["title"] = json!(title);
        history_agy(&fake, json!([entry]), &replay, &reply(LOAD_RESULT));
        let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();
        assert_eq!(transcript.title.as_deref(), Some(want));
        let users = user_items(&transcript.items);
        assert_eq!(users[0], (IDLE_MAIL.1, false, Some(IDLE_MAIL.0)));
        assert!(users[1].0.starts_with("Run this one shell command"));
        assert_eq!(
            users[2..],
            [
                (BUSY_MAIL.1, false, Some(BUSY_MAIL.0)),
                (AFTER_BUSY_MAIL, false, None)
            ]
        );
    }
}

/// agy gives up on a call of a tool after 180 seconds.
#[test]
fn agy_does_not_wait_for_the_user() {
    assert_eq!(Agy.tool_wait(), Some(Duration::from_secs(170)));
}

#[tokio::test]
async fn history_shows_what_a_team_sends_as_live() {
    let fake = Fake::new();
    let work = work_dir(&fake);
    // In the shape of `mail_replay.jsonl`: messages read together follow each other.
    let mut replay = Vec::new();
    let mut want = Vec::new();
    for (prompt, item) in team_prompts() {
        for text in ["typed", &prompt, "more"] {
            replay.push(update(chunk("user_message_chunk", text)));
        }
        replay.push(update(chunk("agent_message_chunk", "OK")));
        want.extend([user("typed"), item, user("more")]);
    }
    let (first, _) = team_prompts().remove(3);
    let mut entry = s1_entry(&work);
    entry["title"] = json!(first);
    history_agy(&fake, json!([entry]), &replay, &reply(LOAD_RESULT));

    let transcript = sessions::history(&fake.env(), S1, &work).await.unwrap();

    assert_eq!(transcript.title.as_deref(), Some("How is\nit going?"));
    let users: Vec<Item> = transcript
        .items
        .into_iter()
        .filter(|item| matches!(item, Item::User { .. }))
        .collect();
    assert_eq!(users, want);
}
