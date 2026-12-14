//! Codex requests as Hub requests and back, from requests Codex 0.149.1 sent
//! (`tests/fixtures/codex/requests/`) and hand-written ones for requests it did not send.

use std::path::Path;

use serde_json::{Value, json};

use super::to_request;
use crate::session::{Question, Request, RequestKind, RequestOption};

/// A recorded request: its method and params.
fn fixture(name: &str) -> (String, Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex/requests")
        .join(name);
    let message: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    (
        message["method"].as_str().unwrap().to_string(),
        message["params"].clone(),
    )
}

fn options(pairs: &[(&str, &str)]) -> Vec<RequestOption> {
    pairs
        .iter()
        .map(|(id, label)| RequestOption {
            id: id.to_string(),
            label: label.to_string(),
        })
        .collect()
}

fn request(method: &str, params: &Value) -> Request {
    to_request("c0", method, params, "", None).unwrap()
}

fn files(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// `item/permissions/requestApproval`, not in the recordings; shaped after the protocol schema.
fn permissions_params() -> Value {
    json!({
        "threadId": "t", "turnId": "u", "itemId": "i", "cwd": "C:\\work\\proj",
        "permissions": {"network": {"enabled": true}},
        "reason": "need net"
    })
}

/// `execCommandApproval`, not in the recordings; shaped after the protocol schema.
fn exec_legacy_params() -> Value {
    json!({
        "conversationId": "t", "callId": "c", "command": ["git", "push"],
        "cwd": "C:\\work\\proj", "reason": "r", "parsedCmd": []
    })
}

/// `applyPatchApproval`, not in the recordings; shaped after the protocol schema.
fn patch_legacy_params() -> Value {
    json!({
        "conversationId": "t", "callId": "c",
        "fileChanges": {
            "a.txt": {"type": "add", "content": "a"},
            "b.txt": {"type": "delete", "content": "b"}
        }
    })
}

fn command_options() -> Vec<RequestOption> {
    options(&[
        ("accept", "Allow once"),
        ("acceptWithExecpolicyAmendment", "Always allow mkdir newdir"),
        ("cancel", "Deny and stop"),
    ])
}

fn legacy_options() -> Vec<RequestOption> {
    options(&[
        ("approved", "Allow once"),
        ("approved_for_session", "Allow for this session"),
        ("abort", "Deny and stop"),
    ])
}

#[test]
fn command_approval() {
    let (method, params) = fixture("command.json");
    assert_eq!(
        to_request("c0", &method, &params, "", None),
        Some(Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Run mkdir newdir".to_string(),
            body: None,
            options: command_options(),
            questions: Vec::new(),
        })
    );
}

#[test]
fn command_approval_with_reason() {
    let (method, params) = fixture("command_reason.json");
    let got = request(&method, &params);
    assert_eq!(got.body.as_deref(), params["reason"].as_str());
    assert!(got.body.is_some());
    assert_eq!(got.title, "Run mkdir newdir");
    assert_eq!(got.options, command_options());
}

#[test]
fn command_approval_full_set() {
    // Codex 0.149.1 never offered all four; the list is written by hand.
    let (method, mut params) = fixture("command.json");
    params["availableDecisions"] = json!(["accept", "acceptForSession", "decline", "cancel"]);
    assert_eq!(
        request(&method, &params).options,
        options(&[
            ("accept", "Allow once"),
            ("acceptForSession", "Allow for this session"),
            ("decline", "Deny"),
            ("cancel", "Deny and stop"),
        ])
    );
}

#[test]
fn command_approval_without_decisions_offers_the_whole_set() {
    let (method, mut params) = fixture("command.json");
    params["availableDecisions"] = Value::Null;
    let ids: Vec<String> = request(&method, &params)
        .options
        .into_iter()
        .map(|option| option.id)
        .collect();
    assert_eq!(ids, ["accept", "acceptForSession", "decline", "cancel"]);
}

#[test]
fn command_approval_keeps_unknown_decisions_and_skips_broken_ones() {
    let (method, mut params) = fixture("command.json");
    params["availableDecisions"] = json!([
        {"applyNetworkPolicyAmendment": {"host": "example.com"}},
        {"two": 1, "keys": 2},
        7,
        "cancel"
    ]);
    assert_eq!(
        request(&method, &params).options,
        options(&[
            ("applyNetworkPolicyAmendment", "applyNetworkPolicyAmendment"),
            ("cancel", "Deny and stop"),
        ])
    );
}

#[test]
fn command_title_falls_back_to_the_command() {
    let (method, mut params) = fixture("command.json");
    params.as_object_mut().unwrap().remove("commandActions");
    assert_eq!(
        request(&method, &params).title,
        format!("Run {}", params["command"].as_str().unwrap())
    );
}

#[test]
fn child_request_has_a_prefix() {
    let (method, params) = fixture("child_command.json");
    let got = to_request("c0", &method, &params, "/root/make_sub1: ", None).unwrap();
    assert_eq!(got.title, "/root/make_sub1: Run mkdir sub1");
}

#[test]
fn file_change_approval() {
    let (method, params) = fixture("file_change.json");
    let one = files(&["note.txt"]);
    let got = to_request("c0", &method, &params, "", Some(&one)).unwrap();
    assert_eq!(
        got,
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Edit note.txt".to_string(),
            body: None,
            options: options(&[
                ("accept", "Allow once"),
                ("acceptForSession", "Allow for this session"),
                ("decline", "Deny"),
                ("cancel", "Deny and stop"),
            ]),
            questions: Vec::new(),
        }
    );

    let two = files(&["a.txt", "b.txt"]);
    let got = to_request("c0", &method, &params, "", Some(&two)).unwrap();
    assert_eq!(got.title, "Edit a.txt, b.txt");

    let got = to_request("c0", &method, &params, "", None).unwrap();
    assert_eq!(got.title, "Edit files");
    let got = to_request("c0", &method, &params, "", Some(&[])).unwrap();
    assert_eq!(got.title, "Edit files");
}

#[test]
fn file_change_with_decisions_offers_them() {
    let (method, mut params) = fixture("file_change.json");
    params["availableDecisions"] = json!(["accept", "cancel"]);
    params["reason"] = json!("why");
    let got = request(&method, &params);
    assert_eq!(
        got.options,
        options(&[("accept", "Allow once"), ("cancel", "Deny and stop")])
    );
    assert_eq!(got.body.as_deref(), Some("why"));
}

#[test]
fn mcp_elicitation() {
    let (method, params) = fixture("mcp_elicitation.json");
    assert_eq!(
        request(&method, &params),
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Allow the hub MCP server to run tool \"hub_echo\"?".to_string(),
            body: None,
            options: options(&[
                ("accept", "Allow"),
                ("decline", "Deny"),
                ("cancel", "Cancel")
            ]),
            questions: Vec::new(),
        }
    );
}

#[test]
fn mcp_elicitation_with_fields() {
    // The recorded form asks for nothing; one field is added by hand.
    let (method, mut params) = fixture("mcp_elicitation.json");
    params["requestedSchema"]["properties"] = json!({"name": {"type": "string"}});
    assert_eq!(
        request(&method, &params).options,
        options(&[("decline", "Deny"), ("cancel", "Cancel")])
    );
}

#[test]
fn user_input_question() {
    let (method, params) = fixture("user_input.json");
    assert_eq!(
        request(&method, &params),
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Question,
            title: "Language".to_string(),
            body: None,
            options: Vec::new(),
            questions: vec![Question {
                id: "language".to_string(),
                text: "Which language should the hello-world script use?".to_string(),
                options: options(&[
                    ("Python (Recommended)", "Python (Recommended)"),
                    ("PowerShell", "PowerShell"),
                ]),
                multi: false,
            }],
        }
    );
}

#[test]
fn user_input_without_a_header_is_a_question() {
    let (method, mut params) = fixture("user_input.json");
    params["questions"][0]
        .as_object_mut()
        .unwrap()
        .remove("header");
    assert_eq!(request(&method, &params).title, "Question");
}

#[test]
fn legacy_and_permission_approvals() {
    assert_eq!(
        request("execCommandApproval", &exec_legacy_params()),
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Run git push".to_string(),
            body: Some("r".to_string()),
            options: legacy_options(),
            questions: Vec::new(),
        }
    );
    assert_eq!(
        request("applyPatchApproval", &patch_legacy_params()),
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Edit a.txt, b.txt".to_string(),
            body: None,
            options: legacy_options(),
            questions: Vec::new(),
        }
    );
    assert_eq!(
        request("item/permissions/requestApproval", &permissions_params()),
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "need net".to_string(),
            body: None,
            options: options(&[("grant", "Allow"), ("deny", "Deny")]),
            questions: Vec::new(),
        }
    );

    let mut no_reason = permissions_params();
    no_reason.as_object_mut().unwrap().remove("reason");
    assert_eq!(
        request("item/permissions/requestApproval", &no_reason).title,
        "Grant more permissions"
    );
}

#[test]
fn missing_fields_do_not_panic() {
    for method in [
        "item/commandExecution/requestApproval",
        "item/fileChange/requestApproval",
        "item/permissions/requestApproval",
        "execCommandApproval",
        "applyPatchApproval",
        "mcpServer/elicitation/request",
        "item/tool/requestUserInput",
    ] {
        for params in [
            json!({}),
            json!(null),
            json!({"questions": [1, {"options": [2]}]}),
        ] {
            assert!(to_request("c0", method, &params, "", None).is_some());
        }
    }
}

#[test]
fn unknown_requests_are_none() {
    for method in ["item/tool/call", "foo/bar"] {
        assert_eq!(to_request("c0", method, &json!({}), "", None), None);
    }
}
