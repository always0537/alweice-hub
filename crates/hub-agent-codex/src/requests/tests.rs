//! Codex requests as Hub requests and back, from requests Codex 0.149.1 sent
//! (`tests/fixtures/codex/requests/`) and hand-written ones for requests it did not send.

use std::path::Path;

use hub_agent_base::session::{Answer, OptionRole, Question, Request, RequestKind, RequestOption};
use serde_json::{Value, json};

use super::{on_interrupt, to_request, to_result};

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

const ONCE: Option<OptionRole> = Some(OptionRole::Once);
const ALWAYS: Option<OptionRole> = Some(OptionRole::Always);

fn options(all: &[(&str, &str, Option<OptionRole>)]) -> Vec<RequestOption> {
    all.iter()
        .map(|(id, label, role)| RequestOption {
            id: id.to_string(),
            label: label.to_string(),
            role: *role,
        })
        .collect()
}

fn request(method: &str, params: &Value) -> Request {
    to_request("c0", method, params, "", None).unwrap()
}

fn strings(names: &[&str]) -> Vec<String> {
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
        ("accept", "Allow once", ONCE),
        (
            "acceptWithExecpolicyAmendment",
            "Always allow mkdir newdir",
            ALWAYS,
        ),
        ("cancel", "Deny and stop", None),
    ])
}

fn legacy_options() -> Vec<RequestOption> {
    options(&[
        ("approved", "Allow once", ONCE),
        ("approved_for_session", "Allow for this session", ALWAYS),
        ("abort", "Deny and stop", None),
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
            ("accept", "Allow once", ONCE),
            ("acceptForSession", "Allow for this session", ALWAYS),
            ("decline", "Deny", None),
            ("cancel", "Deny and stop", None),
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
            (
                "applyNetworkPolicyAmendment",
                "applyNetworkPolicyAmendment",
                None
            ),
            ("cancel", "Deny and stop", None),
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
    let one = strings(&["note.txt"]);
    let got = to_request("c0", &method, &params, "", Some(&one)).unwrap();
    assert_eq!(
        got,
        Request {
            request_id: "c0".to_string(),
            kind: RequestKind::Permission,
            title: "Edit note.txt".to_string(),
            body: None,
            options: options(&[
                ("accept", "Allow once", ONCE),
                ("acceptForSession", "Allow for this session", ALWAYS),
                ("decline", "Deny", None),
                ("cancel", "Deny and stop", None),
            ]),
            questions: Vec::new(),
        }
    );

    let two = strings(&["a.txt", "b.txt"]);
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
        options(&[
            ("accept", "Allow once", ONCE),
            ("cancel", "Deny and stop", None)
        ])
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
                ("accept", "Allow", ONCE),
                ("decline", "Deny", None),
                ("cancel", "Cancel", None)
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
        options(&[("decline", "Deny", None), ("cancel", "Cancel", None)])
    );
}

/// An elicitation in `url` mode, not in the recordings: the recorded one with its mode changed.
fn url_elicitation_params() -> Value {
    json!({
        "threadId": "01a27259-096c-7e83-be15-98af1cc980a6",
        "turnId": "01a27259-2332-7520-bd66-f8279e589f2e",
        "serverName": "hub",
        "mode": "url",
        "_meta": {
            "codex_approval_kind": "mcp_tool_call",
            "persist": ["session", "always"],
            "tool_description": "Echo the given text back.",
            "tool_params": {"text": "hi"},
            "tool_params_display": [{"name": "text", "value": "hi", "display_name": "text"}]
        },
        "message": "Allow the hub MCP server to run tool \"hub_echo\"?",
        "requestedSchema": {"type": "object", "properties": {}}
    })
}

#[test]
fn mcp_elicitation_in_url_mode() {
    assert_eq!(
        request("mcpServer/elicitation/request", &url_elicitation_params()).options,
        options(&[("decline", "Deny", None), ("cancel", "Cancel", None)])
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
                    ("Python (Recommended)", "Python (Recommended)", None),
                    ("PowerShell", "PowerShell", None),
                ]),
                multi: false,
                own: true,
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
            options: options(&[("grant", "Allow", ONCE), ("deny", "Deny", None)]),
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

fn pick(option_id: &str) -> Answer {
    Answer::Option {
        option_id: option_id.to_string(),
    }
}

fn answers(pairs: &[(&str, &[&str])]) -> Answer {
    Answer::Answers {
        own: Default::default(),
        answers: pairs
            .iter()
            .map(|(id, picked)| (id.to_string(), strings(picked)))
            .collect(),
    }
}

#[test]
fn command_results() {
    let (method, params) = fixture("command.json");
    assert_eq!(
        to_result(&method, &params, &pick("accept")),
        json!({"decision": "accept"})
    );
    assert_eq!(
        to_result(&method, &params, &pick("acceptWithExecpolicyAmendment")),
        json!({"decision": {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["mkdir", "newdir"]}}})
    );
    assert_eq!(
        to_result(&method, &params, &pick("cancel")),
        json!({"decision": "cancel"})
    );
}

#[test]
fn file_change_results() {
    let (method, params) = fixture("file_change.json");
    assert_eq!(
        to_result(&method, &params, &pick("decline")),
        json!({"decision": "decline"})
    );
}

#[test]
fn mcp_results() {
    let (method, params) = fixture("mcp_elicitation.json");
    assert_eq!(
        to_result(&method, &params, &pick("accept")),
        json!({"action": "accept", "content": null, "_meta": null})
    );
    assert_eq!(
        to_result(&method, &params, &pick("decline")),
        json!({"action": "decline", "content": null, "_meta": null})
    );
}

#[test]
fn user_input_results() {
    let (method, params) = fixture("user_input.json");
    assert_eq!(
        to_result(
            &method,
            &params,
            &answers(&[("language", &["Python (Recommended)"])])
        ),
        json!({"answers": {"language": {"answers": ["Python (Recommended)"]}}})
    );
    for picked in [answers(&[]), answers(&[("language", &[])])] {
        let Answer::Answers { answers, .. } = picked else {
            unreachable!()
        };
        let typed = Answer::Answers {
            answers,
            own: [("language".to_string(), " Rust ".to_string())].into(),
        };
        assert_eq!(
            to_result(&method, &params, &typed),
            json!({"answers": {"language": {"answers": [" Rust "]}}})
        );
    }
}

#[test]
fn a_question_takes_own_words_when_codex_says_so() {
    let (method, mut params) = fixture("user_input.json");
    params["questions"][0]["isOther"] = json!(false);
    assert!(!request(&method, &params).questions[0].own);
    params["questions"][0]
        .as_object_mut()
        .unwrap()
        .remove("isOther");
    assert!(!request(&method, &params).questions[0].own);
}

#[test]
fn legacy_and_permission_results() {
    let exec = exec_legacy_params();
    let patch = patch_legacy_params();
    for (method, params) in [
        ("execCommandApproval", &exec),
        ("applyPatchApproval", &patch),
    ] {
        assert_eq!(
            to_result(method, params, &pick("approved")),
            json!({"decision": "approved"})
        );
        assert_eq!(
            to_result(method, params, &pick("abort")),
            json!({"decision": "abort"})
        );
    }
    let method = "item/permissions/requestApproval";
    assert_eq!(
        to_result(method, &permissions_params(), &pick("grant")),
        json!({"permissions": {"network": {"enabled": true}}, "scope": "turn"})
    );
    assert_eq!(
        to_result(method, &permissions_params(), &pick("deny")),
        json!({"permissions": {}, "scope": "turn"})
    );
}

#[test]
fn answers_that_do_not_fit_are_denials() {
    let (command, command_params) = fixture("command.json");
    let (form, mut form_params) = fixture("mcp_elicitation.json");
    let (question, question_params) = fixture("user_input.json");
    let any = answers(&[("x", &["y"])]);
    assert_eq!(
        to_result(&command, &command_params, &pick("decline")),
        json!({"decision": "cancel"})
    );
    assert_eq!(
        to_result(&command, &command_params, &any),
        json!({"decision": "cancel"})
    );
    assert_eq!(
        to_result(
            "execCommandApproval",
            &exec_legacy_params(),
            &pick("cancel")
        ),
        json!({"decision": "abort"})
    );
    assert_eq!(
        to_result(
            "item/permissions/requestApproval",
            &permissions_params(),
            &any
        ),
        json!({"permissions": {}, "scope": "turn"})
    );
    assert_eq!(
        to_result(&question, &question_params, &pick("accept")),
        json!({"answers": {}})
    );
    form_params["requestedSchema"]["properties"] = json!({"name": {"type": "string"}});
    assert_eq!(
        to_result(&form, &form_params, &pick("accept")),
        json!({"action": "cancel", "content": null, "_meta": null})
    );
    assert_eq!(
        to_result(
            "mcpServer/elicitation/request",
            &url_elicitation_params(),
            &pick("accept")
        ),
        json!({"action": "cancel", "content": null, "_meta": null})
    );
}

#[test]
fn interrupt_answers() {
    let requests = [
        fixture("command.json"),
        fixture("file_change.json"),
        ("execCommandApproval".to_string(), exec_legacy_params()),
        ("applyPatchApproval".to_string(), patch_legacy_params()),
        (
            "item/permissions/requestApproval".to_string(),
            permissions_params(),
        ),
        fixture("mcp_elicitation.json"),
        fixture("user_input.json"),
        ("foo/bar".to_string(), json!({})),
    ];
    let got: Vec<Option<Value>> = requests
        .iter()
        .map(|(method, params)| on_interrupt(method, params))
        .collect();
    assert_eq!(
        got,
        [
            Some(json!({"decision": "cancel"})),
            Some(json!({"decision": "cancel"})),
            Some(json!({"decision": "abort"})),
            Some(json!({"decision": "abort"})),
            Some(json!({"permissions": {}, "scope": "turn"})),
            Some(json!({"action": "cancel", "content": null, "_meta": null})),
            None,
            None,
        ]
    );
}

/// The result each option of a permission request must send, from the contract's tables.
fn expected_results(method: &str) -> Vec<(&'static str, Value)> {
    let amendment =
        json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["mkdir", "newdir"]}});
    let elicitation = |action: &str| json!({"action": action, "content": null, "_meta": null});
    let legacy = vec![
        ("approved", json!({"decision": "approved"})),
        (
            "approved_for_session",
            json!({"decision": "approved_for_session"}),
        ),
        ("abort", json!({"decision": "abort"})),
    ];
    match method {
        "item/commandExecution/requestApproval" => vec![
            ("accept", json!({"decision": "accept"})),
            (
                "acceptWithExecpolicyAmendment",
                json!({"decision": amendment}),
            ),
            ("cancel", json!({"decision": "cancel"})),
        ],
        "item/fileChange/requestApproval" => vec![
            ("accept", json!({"decision": "accept"})),
            ("acceptForSession", json!({"decision": "acceptForSession"})),
            ("decline", json!({"decision": "decline"})),
            ("cancel", json!({"decision": "cancel"})),
        ],
        "mcpServer/elicitation/request" => vec![
            ("accept", elicitation("accept")),
            ("decline", elicitation("decline")),
            ("cancel", elicitation("cancel")),
        ],
        "execCommandApproval" | "applyPatchApproval" => legacy,
        "item/permissions/requestApproval" => vec![
            (
                "grant",
                json!({"permissions": {"network": {"enabled": true}}, "scope": "turn"}),
            ),
            ("deny", json!({"permissions": {}, "scope": "turn"})),
        ],
        other => panic!("no expected results for {other}"),
    }
}

#[test]
fn every_option_round_trips() {
    let two = strings(&["a.txt", "b.txt"]);
    let one = strings(&["note.txt"]);
    let mut requests: Vec<(String, Value, Option<&[String]>)> = vec![
        {
            let (method, params) = fixture("command.json");
            (method, params, None)
        },
        {
            let (method, params) = fixture("mcp_elicitation.json");
            (method, params, None)
        },
        (
            "execCommandApproval".to_string(),
            exec_legacy_params(),
            None,
        ),
        (
            "applyPatchApproval".to_string(),
            patch_legacy_params(),
            None,
        ),
        (
            "item/permissions/requestApproval".to_string(),
            permissions_params(),
            None,
        ),
    ];
    for changes in [Some(one.as_slice()), Some(two.as_slice()), None] {
        let (method, params) = fixture("file_change.json");
        requests.push((method, params, changes));
    }

    for (method, params, changes) in &requests {
        let request = to_request("c0", method, params, "", *changes).unwrap();
        let expected = expected_results(method);
        let ids: Vec<&str> = request.options.iter().map(|o| o.id.as_str()).collect();
        let expected_ids: Vec<&str> = expected.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, expected_ids, "{method}");
        for (id, result) in expected {
            let answer = pick(id);
            assert_eq!(request.check(&answer), Ok(()), "{method} {id}");
            assert_eq!(to_result(method, params, &answer), result, "{method} {id}");
        }
    }

    // A question request: for each question and each of its options, that option with the
    // first option of every other question.
    let (method, params) = fixture("user_input.json");
    let request = to_request("c0", &method, &params, "", None).unwrap();
    let labels = |question: &Value| -> Vec<String> {
        question["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["label"].as_str().unwrap().to_string())
            .collect()
    };
    let asked = params["questions"].as_array().unwrap();
    assert_eq!(request.questions.len(), asked.len());
    for (index, question) in asked.iter().enumerate() {
        for label in labels(question) {
            let mut picked = std::collections::BTreeMap::new();
            let mut wanted = serde_json::Map::new();
            for (other_index, other) in asked.iter().enumerate() {
                let id = other["id"].as_str().unwrap().to_string();
                let choice = if other_index == index {
                    label.clone()
                } else {
                    labels(other)[0].clone()
                };
                picked.insert(id.clone(), vec![choice.clone()]);
                wanted.insert(id, json!({"answers": [choice]}));
            }
            let answer = Answer::Answers {
                answers: picked,
                own: Default::default(),
            };
            assert_eq!(request.check(&answer), Ok(()), "{label}");
            assert_eq!(
                to_result(&method, &params, &answer),
                json!({"answers": wanted}),
                "{label}"
            );
        }
    }
}
