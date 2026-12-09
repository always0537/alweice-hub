//! The agy adapter's ACP client and session reading, against fake `agy` CLIs.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::Command;

use super::Agy;
use super::acp::{AcpClient, AcpMessage, RpcError};
use super::sessions::ShortLived;
use crate::session::{DriverError, StdioProcess};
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
