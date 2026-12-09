//! The agy adapter's ACP client and session reading, against fake `agy` CLIs.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::Command;

use super::Agy;
use super::acp::{AcpClient, AcpMessage, RpcError};
use super::rfc3339;
use super::sessions::{self, ShortLived};
use crate::session::{DriverError, ExistingSession, StdioProcess};
use crate::{AgentEnv, AgentKind};

/// Strings for `CliScript`.
fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// An ACP client on a fake CLI called `fake-acp` in `dir`.
fn acp_client(dir: &Path, script: &CliScript) -> (AcpClient, PathBuf) {
    let cli = write_recording_cli(dir, "fake-acp", script).unwrap();
    let process = StdioProcess::spawn(Command::new(&cli)).unwrap();
    (AcpClient::new(process), cli)
}

/// Ends the fake CLI (stdin closed, it exits) and returns the lines it read, parsed.
async fn sent_lines(mut client: AcpClient, cli: &Path) -> Vec<Value> {
    client.process().close_stdin();
    client.process().wait_exit().await;
    recorded(cli)
}

/// The lines the fake CLI at `cli` has read so far, parsed.
fn recorded(cli: &Path) -> Vec<Value> {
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
        .send_request("initialize", json!({"protocolVersion": 1}))
        .await
        .unwrap();
    assert_eq!(first, 1);
    assert_eq!(
        client.next_message().await,
        Some(AcpMessage::Response {
            id: 1,
            result: Ok(json!({"ok": true}))
        })
    );
    let second = client
        .send_request("session/list", json!({}))
        .await
        .unwrap();
    assert_eq!(second, 2);
    assert_eq!(
        client.next_message().await,
        Some(AcpMessage::Response {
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

    let id = client
        .send_request("session/load", json!({}))
        .await
        .unwrap();
    assert_eq!(
        client.next_message().await,
        Some(AcpMessage::Response {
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
        Some(AcpMessage::Notification {
            method: "session/update".to_string(),
            params: json!({"sessionId": "s1", "update": {"sessionUpdate": "plan"}}),
        })
    );
    let Some(AcpMessage::Request { id, method, params }) = client.next_message().await else {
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
        .respond_result(&json!(7), json!({"outcome": "x"}))
        .await
        .unwrap();
    client
        .send_notification("session/cancel", json!({"sessionId": "s1"}))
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
        Some(AcpMessage::Notification {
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
const INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"close":{},"load":{},"list":{}}},"agentInfo":{"name":"Antigravity ACP Server","version":"1.5.27"},"authMethods":[]}"#;

/// A rule answering `initialize` with `result`.
fn init_rule(result: &str) -> (String, Vec<String>) {
    (
        "\"initialize\"".to_string(),
        vec![format!(
            r#"{{"jsonrpc":"2.0","id":{{{{id}}}},"result":{result}}}"#
        )],
    )
}

/// A response to the request read, with `result`.
fn reply(result: &str) -> String {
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
fn early_exit_agy(bin: &Path, boom: bool, code: i32) {
    // `>&2 echo boom`, not `echo boom 1>&2`: cmd prints the space before the redirection too.
    let say = if boom { ">&2 echo boom\r\n" } else { "" };
    let text = format!("@echo off\r\n{say}exit /b {code}\r\n");
    std::fs::write(bin.join(format!("{}.cmd", Agy.executable())), text).unwrap();
}

#[cfg(unix)]
fn early_exit_agy(bin: &Path, boom: bool, code: i32) {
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
fn list_rule(sessions: Value) -> (&'static str, Vec<String>) {
    (
        "\"session/list\"",
        vec![reply(&json!({ "sessions": sessions }).to_string())],
    )
}

/// `list_existing` against a fake `agy` whose `session/list` gives `sessions`.
async fn listed(fake: &Fake, cwd: &Path, sessions: Value) -> Vec<ExistingSession> {
    let (on, out) = list_rule(sessions);
    let out: Vec<&str> = out.iter().map(String::as_str).collect();
    fake.agy(&[(on, &out)]);
    sessions::list_existing(&fake.env(), cwd).await.unwrap()
}

fn ids(sessions: &[ExistingSession]) -> Vec<&str> {
    sessions
        .iter()
        .map(|s| s.agent_session_id.as_str())
        .collect()
}

/// `path` as agy writes some folders on Windows: `/C:/Users/...`.
fn slash_drive(path: &Path) -> String {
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
