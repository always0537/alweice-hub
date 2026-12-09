//! The agy adapter's ACP client and session reading, against fake `agy` CLIs.

use std::path::{Path, PathBuf};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tokio::process::Command;

use super::acp::{AcpClient, AcpMessage, RpcError};
use crate::session::StdioProcess;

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
