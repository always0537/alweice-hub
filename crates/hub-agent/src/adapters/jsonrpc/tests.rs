//! The shared JSON-RPC client, against fake agent CLIs.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, Recording, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tokio::process::Command;

use super::{Header, MessageOrExit, RpcClient, RpcError, RpcMessage};
use crate::session::StdioProcess;

fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A client on a fake CLI called `fake-rpc` in `dir`.
fn rpc_client(dir: &Path, script: &CliScript, header: Header) -> (RpcClient, PathBuf) {
    let cli = write_recording_cli(dir, "fake-rpc", script).unwrap();
    let process = StdioProcess::spawn(Command::new(&cli)).unwrap();
    (RpcClient::new(process, header), cli)
}

/// Ends the fake CLI (stdin closed, it exits) and returns the lines it read, parsed.
async fn sent_lines(mut client: RpcClient, cli: &Path) -> Vec<Value> {
    client.process().close_stdin();
    client.process().wait_exit().await;
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// A rule that answers a request whose line contains `"<method>"` with an empty result.
fn empty_result_for(method: &str) -> (String, Vec<String>) {
    (
        format!("\"{method}\""),
        lines(&[r#"{"jsonrpc":"2.0","id":{{id}},"result":{}}"#]),
    )
}

/// Asserts every pid ends within 5 seconds.
async fn assert_gone(pids: &[u32]) {
    let platform = hub_platform::native();
    let started = Instant::now();
    while pids.iter().any(|&pid| platform.is_alive(pid)) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "still alive: {:?}",
            pids.iter()
                .filter(|&&p| platform.is_alive(p))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The recording once the fake CLI has started its grandchild.
async fn recording_with_grandchild(cli: &Path) -> Recording {
    let started = Instant::now();
    loop {
        if let Ok(recording) = read_recording(cli)
            && recording.grandchild_pid.is_some()
        {
            return recording;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no recording");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn required_skips_lines_without_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[
            r#"{"id":1,"result":{}}"#,
            r#"{"method":"x","params":{}}"#,
            r#"{"id":"r1","method":"y","params":{}}"#,
            r#"{"jsonrpc":"1.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"1.0","method":"x","params":{}}"#,
            r#"{"jsonrpc":"2.0","method":"next","params":{"n":1}}"#,
        ]),
        ..CliScript::default()
    };
    let (mut client, _cli) = rpc_client(dir.path(), &script, Header::Required);

    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Notification {
            method: "next".to_string(),
            params: json!({"n": 1}),
        })
    );
}

#[tokio::test]
async fn optional_takes_lines_without_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[
            "not json at all",
            r#"[1,2,3]"#,
            r#"{"id":1,"result":{"a":1}}"#,
            r#"{"id":"a","result":{}}"#,
            r#"{"method":"x","params":{"b":2}}"#,
            r#"{"id":1}"#,
            r#"{"id":"r1","method":"y","params":{"c":3}}"#,
            r#"{"method":5,"params":{}}"#,
            r#"{"id":2,"error":{"code":-32000,"message":"bad"}}"#,
            r#"{"jsonrpc":"1.0","method":"z","params":{}}"#,
        ]),
        ..CliScript::default()
    };
    let (mut client, _cli) = rpc_client(dir.path(), &script, Header::Optional);

    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Response {
            id: 1,
            result: Ok(json!({"a": 1})),
        })
    );
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Notification {
            method: "x".to_string(),
            params: json!({"b": 2}),
        })
    );
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Request {
            id: json!("r1"),
            method: "y".to_string(),
            params: json!({"c": 3}),
        })
    );
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Response {
            id: 2,
            result: Err(RpcError {
                code: -32000,
                message: "bad".to_string(),
            }),
        })
    );
    assert_eq!(
        client.next_message().await,
        Some(RpcMessage::Notification {
            method: "z".to_string(),
            params: json!({}),
        })
    );
}

#[tokio::test]
async fn both_headers_send_the_same_lines() {
    for header in [Header::Required, Header::Optional] {
        let dir = tempfile::tempdir().unwrap();
        let (mut client, cli) = rpc_client(dir.path(), &CliScript::default(), header);

        assert_eq!(client.request("a", json!({"n": 1})).await.unwrap(), 1);
        assert_eq!(client.request("b", json!([])).await.unwrap(), 2);
        client.notify("c", json!({"n": 2})).await.unwrap();
        client
            .respond(&json!("x1"), json!({"ok": true}))
            .await
            .unwrap();
        client.respond_error(&json!(7), -32601, "no").await.unwrap();

        assert_eq!(
            sent_lines(client, &cli).await,
            vec![
                json!({"jsonrpc": "2.0", "id": 1, "method": "a", "params": {"n": 1}}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "b", "params": []}),
                json!({"jsonrpc": "2.0", "method": "c", "params": {"n": 2}}),
                json!({"jsonrpc": "2.0", "id": "x1", "result": {"ok": true}}),
                json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32601, "message": "no"}}),
            ],
            "{header:?}"
        );
    }
}

#[tokio::test]
async fn call_waits_for_its_response() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![(
            "\"work\"".to_string(),
            lines(&[
                r#"{"jsonrpc":"2.0","method":"progress","params":{"p":1}}"#,
                r#"{"jsonrpc":"2.0","id":"x1","method":"fs/read","params":{}}"#,
                r#"{"jsonrpc":"2.0","id":99,"result":{"other":true}}"#,
                r#"{"jsonrpc":"2.0","id":{{id}},"result":{"done":true}}"#,
            ]),
        )],
        ..CliScript::default()
    };
    let (mut client, cli) = rpc_client(dir.path(), &script, Header::Required);

    let mut notifications = Vec::new();
    let result = client
        .call("work", json!({}), |method, params| {
            notifications.push((method.to_string(), params.clone()));
        })
        .await;
    assert_eq!(result, Ok(Ok(json!({"done": true}))));
    assert_eq!(
        notifications,
        vec![("progress".to_string(), json!({"p": 1}))]
    );

    assert_eq!(
        sent_lines(client, &cli).await,
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "work", "params": {}}),
            json!({"jsonrpc": "2.0", "id": "x1", "error": {"code": -32601, "message": "Method not found"}}),
        ]
    );
}

#[tokio::test]
async fn call_returns_the_rpc_error() {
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
    let (mut client, _cli) = rpc_client(dir.path(), &script, Header::Required);

    assert_eq!(
        client.call("session/load", json!({}), |_, _| {}).await,
        Ok(Err(RpcError {
            code: -32002,
            message: "not found".to_string(),
        }))
    );
}

#[tokio::test]
async fn message_then_exit() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: lines(&[r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#]),
        exit_code: 2,
        ..CliScript::default()
    };
    let (mut client, _cli) = rpc_client(dir.path(), &script, Header::Required);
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
async fn end_returns_once_the_process_exits() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![empty_result_for("ping")],
        ..CliScript::default()
    };
    let (mut client, cli) = rpc_client(dir.path(), &script, Header::Required);
    // One round trip first: the process is running and has recorded its pid.
    assert_eq!(
        client.call("ping", json!({}), |_, _| {}).await,
        Ok(Ok(json!({})))
    );
    let pid = read_recording(&cli).unwrap().pid;

    let started = Instant::now();
    client.end(Duration::from_secs(3)).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert_gone(&[pid]).await;
}

#[tokio::test]
async fn end_kills_a_process_that_stays() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![empty_result_for("ping")],
        stay_after_eof: true,
        ..CliScript::default()
    };
    let (mut client, cli) = rpc_client(dir.path(), &script, Header::Required);
    // One round trip first: the process is running and has recorded its pid.
    assert_eq!(
        client.call("ping", json!({}), |_, _| {}).await,
        Ok(Ok(json!({})))
    );
    let pid = read_recording(&cli).unwrap().pid;

    let wait = Duration::from_millis(300);
    let started = Instant::now();
    client.end(wait).await;
    let took = started.elapsed();
    assert!(took >= wait && took < Duration::from_secs(5), "{took:?}");
    assert_gone(&[pid]).await;
}

#[tokio::test]
async fn kill_ends_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    };
    let (mut client, cli) = rpc_client(dir.path(), &script, Header::Required);
    let recording = recording_with_grandchild(&cli).await;

    client.kill();
    let pids = [
        recording.pid,
        recording.grandchild_pid.expect("a grandchild"),
    ];
    assert_gone(&pids).await;
    // Still held, so it is `kill` and not the drop that ended them.
    drop(client);
}
