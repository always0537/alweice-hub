use serde_json::json;

use super::command::Runs;
use super::*;

fn to_json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn events_serialize_as_designed() {
    let cases = [(
        SessionEvent::Text {
            message_id: "m3".into(),
            delta: "我先讀".into(),
        },
        json!({"type": "text", "data": {"messageId": "m3", "delta": "我先讀"}}),
    )];
    for (event, want) in cases {
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);
    }
}

#[test]
fn items_serialize_as_designed() {
    let cases = [
        (
            Item::User {
                text: "hi".into(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            json!({"type": "user", "text": "hi"}),
        ),
        (
            Item::Assistant {
                text: "…".into(),
                message_id: Some("m3".into()),
            },
            json!({"type": "assistant", "text": "…", "messageId": "m3"}),
        ),
        (
            Item::plain_tool("Read src/main.rs", Some(true), Some("t1".into())),
            json!({"type": "tool", "title": "Read src/main.rs", "ok": true, "toolCallId": "t1", "kind": null, "target": null, "input": null, "output": null, "diff": null, "todos": null, "truncated": false}),
        ),
    ];
    for (item, want) in cases {
        assert_eq!(to_json(&item), want);
        assert_eq!(serde_json::from_value::<Item>(want).unwrap(), item);
    }
}

#[test]
fn existing_serializes_as_designed() {
    let known = ExistingSession {
        agent_session_id: "8f1c2a4e-0000-4000-8000-000000000001".into(),
        title: "重構 main.rs".into(),
        updated_at: Some(1765180800),
    };
    assert_eq!(
        to_json(&known),
        json!({
            "agentSessionId": "8f1c2a4e-0000-4000-8000-000000000001",
            "title": "重構 main.rs",
            "updatedAt": 1765180800
        })
    );
    let unknown = ExistingSession {
        agent_session_id: "8f1c2a4e-0000-4000-8000-000000000002".into(),
        title: String::new(),
        updated_at: None,
    };
    assert_eq!(
        to_json(&unknown),
        json!({
            "agentSessionId": "8f1c2a4e-0000-4000-8000-000000000002",
            "title": "",
            "updatedAt": null
        })
    );
}

#[test]
fn optional_fields_are_left_out_but_ok_null_stays() {
    let assistant = Item::Assistant {
        text: "a".into(),
        message_id: None,
    };
    assert_eq!(
        to_json(&assistant),
        json!({"type": "assistant", "text": "a"})
    );
    let tool = Item::plain_tool("Run b", None, None);
    let value = to_json(&tool);
    assert_eq!(
        value,
        json!({"type": "tool", "title": "Run b", "ok": null, "kind": null, "target": null, "input": null, "output": null, "diff": null, "todos": null, "truncated": false})
    );
    assert!(value.as_object().unwrap().contains_key("ok"));
    assert!(!value.as_object().unwrap().contains_key("toolCallId"));
}

#[test]
fn session_id_must_be_a_uuid() {
    for good in [
        "8f1c2a4e-0000-4000-8000-000000000001",
        "8F1C2A4E-0000-4000-8000-00000000000A",
    ] {
        assert!(valid_session_id(good), "{good}");
    }
    for bad in [
        "",
        "8f1c2a4e-0000-4000-8000-00000000000",
        "8f1c2a4e-0000-4000-8000-0000000000011",
        "8f1c2a4e0-000-4000-8000-000000000001",
        "8f1c2a4g-0000-4000-8000-000000000001",
        "8f1c2a4e-0000-4000-8000-00000000/001",
        "8f1c2a4e-0000-4000-8000-0000000000..",
        "8f1c2a4e-0000-4000-8000-00000000\\001",
        " 8f1c2a4e-0000-4000-8000-000000000001",
        "8f1c2a4e-0000-4000-8000-000000000001 ",
        "8f1c2a4e000040008000000000000001",
        "../../../../../../../../etc/passwd00",
    ] {
        assert!(!valid_session_id(bad), "{bad}");
    }
}

#[test]
fn driver_errors_show_their_text() {
    for (err, text) in [
        (DriverError::Spawn("no such file".into()), "no such file"),
        (DriverError::Protocol("bad line".into()), "bad line"),
        (DriverError::Rejected("plan mode".into()), "plan mode"),
    ] {
        assert!(err.to_string().contains(text), "{err}");
    }
}

fn text(message_id: &str, delta: &str) -> SessionEvent {
    SessionEvent::Text {
        message_id: message_id.into(),
        delta: delta.into(),
    }
}

fn tool_call(id: &str, title: &str) -> SessionEvent {
    SessionEvent::plain_tool_call(id, title)
}

fn tool_result(id: &str, ok: bool) -> SessionEvent {
    SessionEvent::plain_tool_result(id, ok)
}

fn assistant(text: &str, message_id: &str) -> Item {
    Item::Assistant {
        text: text.into(),
        message_id: Some(message_id.into()),
    }
}

fn tool(title: &str, ok: Option<bool>, id: &str) -> Item {
    Item::plain_tool(title, ok, Some(id.into()))
}

fn user(text: &str) -> Item {
    Item::User {
        text: text.into(),
        sent: true,
        mid_turn: false,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    }
}

#[test]
fn folder_joins_text_of_one_message() {
    assert_eq!(
        fold(&[text("m1", "a"), text("m1", "b")]),
        [assistant("ab", "m1")]
    );
}

#[test]
fn folder_starts_a_new_item_after_another_item() {
    assert_eq!(
        fold(&[text("m1", "a"), tool_call("t1", "Read a"), text("m1", "b")]),
        [
            assistant("a", "m1"),
            tool("Read a", None, "t1"),
            assistant("b", "m1")
        ]
    );
}

#[test]
fn folder_splits_different_messages() {
    assert_eq!(
        fold(&[text("m1", "a"), text("m2", "b")]),
        [assistant("a", "m1"), assistant("b", "m2")]
    );
}

#[test]
fn folder_fills_tool_results_by_id() {
    let events = [
        tool_call("t1", "Read a"),
        tool_call("t2", "Run b"),
        tool_result("t1", false),
    ];
    let want = [tool("Read a", Some(false), "t1"), tool("Run b", None, "t2")];
    assert_eq!(fold(&events), want);
    let mut with_unknown = events.to_vec();
    with_unknown.push(tool_result("t9", true));
    assert_eq!(fold(&with_unknown), want);
}

#[test]
fn folder_push_user_adds_one_item_each_time() {
    let mut folder = Folder::new();
    folder.push_user("hi", true);
    folder.push_event(&text("m1", "yo"));
    folder.push_user("again", true);
    assert_eq!(
        folder.items(),
        [user("hi"), assistant("yo", "m1"), user("again")]
    );
    folder.push_user("more", true);
    assert_eq!(
        folder.items(),
        [
            user("hi"),
            assistant("yo", "m1"),
            user("again"),
            user("more")
        ]
    );
}

#[test]
fn fold_equals_pushing_one_by_one() {
    let events = [
        text("m1", "a"),
        text("m1", "b"),
        tool_call("t1", "Read a"),
        tool_result("t1", true),
        text("m1", "c"),
        text("m2", "d"),
        tool_call("t2", "Run b"),
    ];
    let mut folder = Folder::new();
    for event in &events {
        folder.push_event(event);
    }
    assert_eq!(fold(&events), folder.items());
    assert_eq!(fold(&[]), []);
}

#[tokio::test]
async fn unsupported_driver_says_so() {
    let home = tempfile::tempdir().unwrap();
    let env = crate::AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let want = DriverError::Protocol("sessions are not supported for this agent yet".into());
    assert_eq!(not_supported(), want);
    let driver: &dyn SessionDriver = &UNSUPPORTED;
    assert_eq!(
        driver
            .history(ctx, "8f1c2a4e-0000-4000-8000-000000000001", home.path())
            .await,
        Err(want.clone())
    );
    assert_eq!(driver.list_existing(ctx, home.path()).await, Err(want));
}

#[test]
fn exit_reason_rules() {
    let info = |code: Option<i32>, tail: &[&str]| ExitInfo {
        code,
        stderr_tail: tail.iter().map(|s| s.to_string()).collect(),
    };
    assert_eq!(info(Some(1), &[]).reason().as_deref(), Some("exit code 1"));
    let long = "x".repeat(250);
    assert_eq!(
        info(Some(1), &[&long]).reason(),
        Some(format!("exit code 1: {}", "x".repeat(200)))
    );
    let wide = "字".repeat(250);
    assert_eq!(
        info(Some(1), &[&wide]).reason(),
        Some(format!("exit code 1: {}", "字".repeat(200)))
    );
    assert_eq!(
        info(Some(1), &["first", "boom \r"]).reason().as_deref(),
        Some("exit code 1: boom")
    );
    assert_eq!(info(None, &[]).reason().as_deref(), Some("terminated"));
    assert_eq!(
        info(None, &["killed it"]).reason().as_deref(),
        Some("terminated: killed it")
    );
    assert_eq!(info(Some(0), &["anything"]).reason(), None);
    assert_eq!(
        info(Some(3), &["  ", "", " \r"]).reason().as_deref(),
        Some("exit code 3")
    );
    assert_eq!(
        info(Some(2), &["the cause", "", "\t"]).reason().as_deref(),
        Some("exit code 2: the cause")
    );
}

fn choice(id: &str, name: &str) -> Choice {
    Choice {
        id: id.into(),
        name: name.into(),
    }
}

fn option(id: &str, label: &str) -> RequestOption {
    RequestOption {
        id: id.into(),
        label: label.into(),
        role: None,
    }
}

fn permission_request() -> Request {
    Request {
        request_id: "q1".into(),
        kind: RequestKind::Permission,
        title: "Run cargo test".into(),
        body: None,
        options: vec![
            option("allow", "Allow once"),
            option("s0", "Always allow Bash(cargo test:*)"),
            option("deny", "Deny"),
        ],
        questions: vec![],
    }
}

fn permission_json() -> serde_json::Value {
    json!({
        "requestId": "q1", "kind": "permission", "title": "Run cargo test", "body": null,
        "options": [
            {"id": "allow", "label": "Allow once"},
            {"id": "s0", "label": "Always allow Bash(cargo test:*)"},
            {"id": "deny", "label": "Deny"}
        ]
    })
}

#[test]
fn efforts_have_names() {
    let names = ["low", "medium", "high", "xhigh", "max", "ultra", ""].map(|id| {
        let choice = Choice::effort(id);
        assert_eq!(choice.id, id);
        choice.name
    });
    assert_eq!(
        names,
        ["Low", "Medium", "High", "Extra high", "Max", "Ultra", ""]
    );
}

#[test]
fn live_events_serialize_as_designed() {
    let cases = [
        (
            SessionEvent::Ready {
                agent_session_id: "8f1c".into(),
                models: vec![choice("default", "Default (recommended)")],
                model: Some("default".into()),
                modes: vec![choice("default", "Ask before edits")],
                mode: Some("default".into()),
                efforts: vec![choice("high", "High")],
                effort: Some("high".into()),
            },
            json!({"type": "ready", "data": {
                "agentSessionId": "8f1c",
                "models": [{"id": "default", "name": "Default (recommended)"}],
                "model": "default",
                "modes": [{"id": "default", "name": "Ask before edits"}],
                "mode": "default",
                "efforts": [{"id": "high", "name": "High"}],
                "effort": "high"
            }}),
        ),
        (
            SessionEvent::Ready {
                agent_session_id: "8f1c".into(),
                models: vec![],
                model: None,
                modes: vec![],
                mode: None,
                efforts: vec![],
                effort: None,
            },
            json!({"type": "ready", "data": {
                "agentSessionId": "8f1c", "models": [], "model": null, "modes": [], "mode": null,
                "efforts": [], "effort": null
            }}),
        ),
        (
            SessionEvent::History {
                items: vec![user("hi")],
            },
            json!({"type": "history", "data": {"items": [{"type": "user", "text": "hi"}]}}),
        ),
        (
            SessionEvent::TurnStarted {},
            json!({"type": "turn_started", "data": {}}),
        ),
        (
            SessionEvent::Request(permission_request()),
            json!({"type": "request", "data": permission_json()}),
        ),
        (
            SessionEvent::RequestClosed {
                request_id: "q1".into(),
                outcome: RequestOutcome::Answered,
                label: Some("Allow once".into()),
                by: None,
            },
            json!({"type": "request_closed", "data": {
                "requestId": "q1", "outcome": "answered", "label": "Allow once"
            }}),
        ),
        (
            SessionEvent::RequestClosed {
                request_id: "q1".into(),
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            },
            json!({"type": "request_closed", "data": {
                "requestId": "q1", "outcome": "cancelled", "label": null
            }}),
        ),
        (
            SessionEvent::TurnEnded(TurnEnd::Done),
            json!({"type": "turn_ended", "data": {"reason": "done"}}),
        ),
        (
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
            json!({"type": "turn_ended", "data": {"reason": "interrupted"}}),
        ),
        (
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "boom".into(),
            }),
            json!({"type": "turn_ended", "data": {"reason": "error", "message": "boom"}}),
        ),
        (
            SessionEvent::ModelChanged {
                model: "sonnet".into(),
            },
            json!({"type": "model_changed", "data": {"model": "sonnet"}}),
        ),
        (
            SessionEvent::ModeChanged {
                mode: "plan".into(),
            },
            json!({"type": "mode_changed", "data": {"mode": "plan"}}),
        ),
        (
            SessionEvent::EffortChanged {
                efforts: vec![choice("high", "High")],
                effort: Some("high".into()),
            },
            json!({"type": "effort_changed", "data": {
                "efforts": [{"id": "high", "name": "High"}], "effort": "high"
            }}),
        ),
        (
            SessionEvent::Title {
                title: "重構 main.rs 的錯誤處理".into(),
                by_user: false,
            },
            json!({"type": "title", "data": {"title": "重構 main.rs 的錯誤處理", "byUser": false}}),
        ),
        (
            SessionEvent::Title {
                title: "PRD-30 調查".into(),
                by_user: true,
            },
            json!({"type": "title", "data": {"title": "PRD-30 調查", "byUser": true}}),
        ),
        (
            SessionEvent::Exited {
                reason: Some("exit code 1: boom".into()),
            },
            json!({"type": "exited", "data": {"reason": "exit code 1: boom"}}),
        ),
        (
            SessionEvent::Exited { reason: None },
            json!({"type": "exited", "data": {"reason": null}}),
        ),
    ];
    for (event, want) in cases {
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);
    }
}

#[test]
fn title_without_by_user_reads_as_false() {
    let event: SessionEvent =
        serde_json::from_value(json!({"type": "title", "data": {"title": "x"}})).unwrap();
    assert_eq!(
        event,
        SessionEvent::Title {
            title: "x".into(),
            by_user: false,
        }
    );
}

#[test]
fn requests_serialize_as_designed() {
    let permission = permission_request();
    let value = to_json(&permission);
    assert_eq!(value, permission_json());
    assert!(value.as_object().unwrap().contains_key("body"));
    assert!(!value.as_object().unwrap().contains_key("questions"));
    assert_eq!(
        serde_json::from_value::<Request>(value).unwrap(),
        permission
    );

    let question = Request {
        request_id: "q2".into(),
        kind: RequestKind::Question,
        title: "Pick".into(),
        body: None,
        options: vec![],
        questions: vec![Question {
            id: "0".into(),
            text: "Which file?".into(),
            options: vec![option("0", "a.rs")],
            multi: false,
            own: false,
        }],
    };
    let want = json!({
        "requestId": "q2", "kind": "question", "title": "Pick", "body": null, "options": [],
        "questions": [{"id": "0", "text": "Which file?", "options": [{"id": "0", "label": "a.rs"}], "multi": false}]
    });
    assert_eq!(to_json(&question), want);
    assert_eq!(serde_json::from_value::<Request>(want).unwrap(), question);

    let mut own = question.clone();
    own.questions[0].own = true;
    let value = to_json(&own);
    assert_eq!(value["questions"][0]["own"], true);
    assert_eq!(serde_json::from_value::<Request>(value).unwrap(), own);

    let plan = Request {
        request_id: "q3".into(),
        kind: RequestKind::Plan,
        title: "Plan".into(),
        body: Some("1. Do it".into()),
        options: vec![option("yes", "Approve")],
        questions: vec![],
    };
    let want = json!({
        "requestId": "q3", "kind": "plan", "title": "Plan", "body": "1. Do it",
        "options": [{"id": "yes", "label": "Approve"}]
    });
    assert_eq!(to_json(&plan), want);
    assert_eq!(serde_json::from_value::<Request>(want).unwrap(), plan);
}

#[test]
fn live_items_serialize_as_designed() {
    let cases = [
        (
            Item::Request {
                kind: RequestKind::Permission,
                title: "Run cargo test".into(),
                label: None,
                by: None,
            },
            json!({"type": "request", "kind": "permission", "title": "Run cargo test", "label": null}),
        ),
        (
            Item::Request {
                kind: RequestKind::Question,
                title: "Pick".into(),
                label: Some("a.rs".into()),
                by: None,
            },
            json!({"type": "request", "kind": "question", "title": "Pick", "label": "a.rs"}),
        ),
        (
            Item::Notice {
                text: "Interrupted.".into(),
            },
            json!({"type": "notice", "text": "Interrupted."}),
        ),
        (user("hi"), json!({"type": "user", "text": "hi"})),
        (
            Item::User {
                text: "hi".into(),
                sent: false,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            json!({"type": "user", "text": "hi", "sent": false}),
        ),
    ];
    for (item, want) in cases {
        let value = to_json(&item);
        assert_eq!(value, want);
        assert_eq!(serde_json::from_value::<Item>(want).unwrap(), item);
    }
    let cancelled = to_json(&Item::Request {
        kind: RequestKind::Plan,
        title: "t".into(),
        label: None,
        by: None,
    });
    assert!(cancelled.as_object().unwrap().contains_key("label"));
    assert!(
        !to_json(&user("hi"))
            .as_object()
            .unwrap()
            .contains_key("sent")
    );
    assert_eq!(
        serde_json::from_value::<Item>(json!({"type": "user", "text": "hi"})).unwrap(),
        Item::User {
            text: "hi".into(),
            sent: true,
            mid_turn: false,
            pictures: Vec::new(),
            mail: None,
            notes: Vec::new(),
        }
    );
}

#[test]
fn answers_read_both_shapes() {
    let option = json!({"optionId": "allow"});
    let want = Answer::Option {
        option_id: "allow".into(),
    };
    assert_eq!(
        serde_json::from_value::<Answer>(option.clone()).unwrap(),
        want
    );
    assert_eq!(to_json(&want), option);

    let answers = json!({"answers": {"0": ["0", "1"]}});
    let want = Answer::Answers {
        answers: [("0".to_string(), vec!["0".to_string(), "1".to_string()])]
            .into_iter()
            .collect(),
        own: Default::default(),
    };
    assert_eq!(
        serde_json::from_value::<Answer>(answers.clone()).unwrap(),
        want
    );
    assert_eq!(to_json(&want), answers);

    let typed = json!({"answers": {"0": ["1"]}, "own": {"0": " Purple "}});
    let want = own_answers(&[("0", &["1"])], &[("0", " Purple ")]);
    assert_eq!(
        serde_json::from_value::<Answer>(typed.clone()).unwrap(),
        want
    );
    assert_eq!(to_json(&want), typed);
}

fn pick(option_id: &str) -> Answer {
    Answer::Option {
        option_id: option_id.into(),
    }
}

fn answers(pairs: &[(&str, &[&str])]) -> Answer {
    own_answers(pairs, &[])
}

/// An answer to questions with the person's own words for some.
fn own_answers(pairs: &[(&str, &[&str])], own: &[(&str, &str)]) -> Answer {
    Answer::Answers {
        own: own
            .iter()
            .map(|(q, text)| (q.to_string(), text.to_string()))
            .collect(),
        answers: pairs
            .iter()
            .map(|(q, ids)| (q.to_string(), ids.iter().map(|id| id.to_string()).collect()))
            .collect(),
    }
}

#[test]
fn check_option_answers() {
    let permission = permission_request();
    assert_eq!(permission.check(&pick("allow")), Ok(()));
    assert_eq!(permission.check(&pick("deny")), Ok(()));
    assert_eq!(permission.check(&pick("nope")), Err(BadAnswer));
    assert_eq!(
        permission.check(&answers(&[("0", &["allow"])])),
        Err(BadAnswer)
    );

    let plan = Request {
        kind: RequestKind::Plan,
        body: Some("1. Do it".into()),
        ..permission_request()
    };
    assert_eq!(plan.check(&pick("s0")), Ok(()));
    assert_eq!(plan.check(&pick("")), Err(BadAnswer));
    assert_eq!(plan.check(&answers(&[])), Err(BadAnswer));
}

#[test]
fn check_question_answers() {
    let request = Request {
        request_id: "q1".into(),
        kind: RequestKind::Question,
        title: "Pick".into(),
        body: None,
        options: vec![],
        questions: vec![
            Question {
                id: "0".into(),
                text: "Which file?".into(),
                options: vec![option("0", "a.rs"), option("1", "b.rs")],
                multi: false,
                own: false,
            },
            Question {
                id: "1".into(),
                text: "Which checks?".into(),
                options: vec![
                    option("0", "fmt"),
                    option("1", "clippy"),
                    option("2", "test"),
                ],
                multi: true,
                own: false,
            },
        ],
    };
    assert_eq!(
        request.check(&answers(&[("0", &["1"]), ("1", &["0", "2"])])),
        Ok(())
    );
    assert_eq!(
        request.check(&answers(&[("0", &["0"]), ("1", &["1"])])),
        Ok(())
    );
    let bad: [(&str, Answer); 7] = [
        ("a question left out", answers(&[("0", &["0"])])),
        (
            "a question that does not exist",
            answers(&[("0", &["0"]), ("1", &["0"]), ("2", &["0"])]),
        ),
        ("nothing picked", answers(&[("0", &["0"]), ("1", &[])])),
        (
            "one option twice",
            answers(&[("0", &["0"]), ("1", &["1", "1"])]),
        ),
        (
            "two for one that is not multi",
            answers(&[("0", &["0", "1"]), ("1", &["0"])]),
        ),
        (
            "an option not offered",
            answers(&[("0", &["0"]), ("1", &["9"])]),
        ),
        ("an option answer", pick("0")),
    ];
    for (why, answer) in bad {
        assert_eq!(request.check(&answer), Err(BadAnswer), "{why}");
    }
}

#[test]
fn check_own_answers() {
    let question = |id: &str, multi: bool, own: bool| Question {
        id: id.into(),
        text: "Which?".into(),
        options: vec![option("0", "a"), option("1", "b")],
        multi,
        own,
    };
    let request = |questions: Vec<Question>| Request {
        request_id: "q1".into(),
        kind: RequestKind::Question,
        title: "Pick".into(),
        body: None,
        options: vec![],
        questions,
    };
    let one = request(vec![question("0", false, true)]);
    let multi = request(vec![question("0", true, true)]);
    let closed = request(vec![question("0", true, false)]);
    let two = request(vec![
        question("0", false, true),
        question("1", false, false),
    ]);
    let typed: &[(&str, &str)] = &[("0", " Purple ")];
    for (why, request, answer, ok) in [
        ("typed", &one, own_answers(&[("0", &[])], typed), true),
        ("typed, no picks given", &one, own_answers(&[], typed), true),
        ("picked", &one, answers(&[("0", &["1"])]), true),
        (
            "both, one",
            &one,
            own_answers(&[("0", &["1"])], typed),
            false,
        ),
        ("neither", &one, answers(&[("0", &[])]), false),
        ("blank", &one, own_answers(&[], &[("0", " \n")]), false),
        (
            "blank beside a pick",
            &multi,
            own_answers(&[("0", &["1"])], &[("0", " ")]),
            false,
        ),
        (
            "both, multi",
            &multi,
            own_answers(&[("0", &["0", "1"])], typed),
            true,
        ),
        (
            "typed, multi",
            &multi,
            own_answers(&[("0", &[])], typed),
            true,
        ),
        (
            "not taken",
            &closed,
            own_answers(&[("0", &["1"])], typed),
            false,
        ),
        (
            "one typed, one picked",
            &two,
            own_answers(&[("1", &["0"])], typed),
            true,
        ),
        ("the other left out", &two, own_answers(&[], typed), false),
        (
            "a question that does not exist",
            &one,
            own_answers(&[("0", &["1"])], &[("9", "x")]),
            false,
        ),
    ] {
        assert_eq!(request.check(&answer).is_ok(), ok, "{why}");
    }
}

fn request_event(id: &str, kind: RequestKind, title: &str) -> SessionEvent {
    SessionEvent::Request(Request {
        request_id: id.into(),
        kind,
        title: title.into(),
        body: None,
        options: vec![option("allow", "Allow once")],
        questions: vec![],
    })
}

fn closed(id: &str, outcome: RequestOutcome, label: Option<&str>) -> SessionEvent {
    SessionEvent::RequestClosed {
        request_id: id.into(),
        outcome,
        label: label.map(str::to_string),
        by: None,
    }
}

#[test]
fn folder_turns_closed_requests_into_items() {
    let mut folder = Folder::new();
    folder.push_event(&request_event("q1", RequestKind::Permission, "Run x"));
    assert_eq!(folder.items(), []);
    folder.push_event(&closed("q1", RequestOutcome::Answered, Some("Allow once")));
    let answered = Item::Request {
        kind: RequestKind::Permission,
        title: "Run x".into(),
        label: Some("Allow once".into()),
        by: None,
    };
    assert_eq!(folder.items(), std::slice::from_ref(&answered));

    folder.push_event(&request_event("q2", RequestKind::Question, "Pick"));
    folder.push_event(&closed("q2", RequestOutcome::Cancelled, None));
    let cancelled = Item::Request {
        kind: RequestKind::Question,
        title: "Pick".into(),
        label: None,
        by: None,
    };
    assert_eq!(folder.items(), [answered.clone(), cancelled.clone()]);

    // Never requested, or already closed: nothing.
    folder.push_event(&closed("q9", RequestOutcome::Answered, Some("Allow once")));
    folder.push_event(&closed("q1", RequestOutcome::Cancelled, None));
    assert_eq!(folder.items(), [answered, cancelled]);
}

#[test]
fn folder_turns_turn_ends_into_notices() {
    let items = fold(&[
        SessionEvent::TurnEnded(TurnEnd::Done),
        SessionEvent::TurnEnded(TurnEnd::Interrupted),
        SessionEvent::TurnEnded(TurnEnd::Error {
            message: "boom".into(),
        }),
    ]);
    assert_eq!(
        items,
        [
            Item::Notice {
                text: "Interrupted.".into(),
            },
            Item::Notice {
                text: "This turn failed: boom".into(),
            },
        ]
    );
}

#[test]
fn folder_push_user_keeps_sent() {
    let mut folder = Folder::new();
    folder.push_user("a", true);
    folder.push_user("b", false);
    for event in [
        SessionEvent::Ready {
            agent_session_id: "8f1c".into(),
            models: vec![choice("default", "Default")],
            model: Some("default".into()),
            modes: vec![],
            mode: None,
            efforts: vec![],
            effort: None,
        },
        SessionEvent::History {
            items: vec![user("old")],
        },
        SessionEvent::TurnStarted {},
        SessionEvent::ModelChanged { model: "m2".into() },
        SessionEvent::ModeChanged {
            mode: "plan".into(),
        },
        SessionEvent::EffortChanged {
            efforts: vec![],
            effort: None,
        },
        SessionEvent::Title {
            title: "T".into(),
            by_user: false,
        },
        SessionEvent::Exited { reason: None },
    ] {
        folder.push_event(&event);
    }
    assert_eq!(
        folder.items(),
        [
            Item::User {
                text: "a".into(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            Item::User {
                text: "b".into(),
                sent: false,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
        ]
    );
}

#[tokio::test]
async fn unsupported_driver_cannot_start() {
    let home = tempfile::tempdir().unwrap();
    let env = crate::AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let spec = StartSpec {
        cwd: home.path().to_path_buf(),
        resume: None,
        agent_mcp: None,
        plugins: None,
        variables: Variables::default(),
    };
    let driver: &dyn SessionDriver = &UNSUPPORTED;
    let Err(err) = driver.start(ctx, spec).await else {
        panic!("started");
    };
    assert_eq!(err, not_supported());
}

#[test]
fn live_session_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Box<dyn LiveSession>>();
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), DriverError>>();
    let _: Reply = rx;
    drop(tx);
}

fn edit_diff() -> ToolDiff {
    ToolDiff {
        path: "src/main.rs".into(),
        old_text: Some("fn a() {}\n".into()),
        new_text: "fn b() {}\n".into(),
    }
}

#[test]
fn tool_events_serialize_with_details() {
    let cases = [
        (
            SessionEvent::ToolCall {
                tool_call_id: "t1".into(),
                title: "Edit src/main.rs".into(),
                kind: Some(ToolKind::Edit),
                target: Some("src/main.rs".into()),
                input: None,
                diff: Some(edit_diff()),
                todos: None,
                picture: None,
                truncated: false,
            },
            json!({"type":"tool_call","data":{"toolCallId":"t1","title":"Edit src/main.rs","kind":"edit","target":"src/main.rs","input":null,"diff":{"path":"src/main.rs","oldText":"fn a() {}\n","newText":"fn b() {}\n"},"todos":null,"truncated":false}}),
        ),
        (
            SessionEvent::plain_tool_result("t1", true),
            json!({"type":"tool_result","data":{"toolCallId":"t1","ok":true,"output":null,"diff":null,"title":null,"kind":null,"target":null,"todos":null,"truncated":false}}),
        ),
        (
            SessionEvent::ToolCall {
                tool_call_id: "t2".into(),
                title: "Run cargo test".into(),
                kind: Some(ToolKind::Execute),
                target: Some("cargo test".into()),
                input: Some("{\n  \"command\": \"cargo test\"\n}".into()),
                diff: None,
                todos: None,
                picture: None,
                truncated: false,
            },
            json!({"type":"tool_call","data":{"toolCallId":"t2","title":"Run cargo test","kind":"execute","target":"cargo test","input":"{\n  \"command\": \"cargo test\"\n}","diff":null,"todos":null,"truncated":false}}),
        ),
        (
            SessionEvent::ToolResult {
                tool_call_id: "t2".into(),
                ok: true,
                output: Some("test result: ok. 12 passed".into()),
                diff: None,
                title: None,
                kind: None,
                target: None,
                todos: None,
                picture: None,
                truncated: false,
            },
            json!({"type":"tool_result","data":{"toolCallId":"t2","ok":true,"output":"test result: ok. 12 passed","diff":null,"title":null,"kind":null,"target":null,"todos":null,"truncated":false}}),
        ),
        (
            SessionEvent::ToolCall {
                tool_call_id: "t3".into(),
                title: "TaskUpdate".into(),
                kind: Some(ToolKind::Todos),
                target: None,
                input: None,
                diff: None,
                todos: Some(todos(TodoOp::Remove, Some("1"), None, None)),
                picture: None,
                truncated: false,
            },
            json!({"type":"tool_call","data":{"toolCallId":"t3","title":"TaskUpdate","kind":"todos","target":null,"input":null,"diff":null,"todos":{"op":"remove","items":[{"id":"1","text":null,"status":null}]},"truncated":false}}),
        ),
        (
            SessionEvent::ToolResult {
                tool_call_id: "t4".into(),
                ok: true,
                output: None,
                diff: None,
                title: None,
                kind: None,
                target: None,
                todos: Some(todos(
                    TodoOp::Add,
                    Some("3"),
                    Some("回答"),
                    Some(TodoStatus::Pending),
                )),
                picture: None,
                truncated: false,
            },
            json!({"type":"tool_result","data":{"toolCallId":"t4","ok":true,"output":null,"diff":null,"title":null,"kind":null,"target":null,"todos":{"op":"add","items":[{"id":"3","text":"回答","status":"pending"}]},"truncated":false}}),
        ),
    ];
    for (event, want) in cases {
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);
    }
    // Every kind's JSON name, and back.
    let names = [
        (ToolKind::Read, "read"),
        (ToolKind::Edit, "edit"),
        (ToolKind::Write, "write"),
        (ToolKind::Delete, "delete"),
        (ToolKind::Move, "move"),
        (ToolKind::Search, "search"),
        (ToolKind::Execute, "execute"),
        (ToolKind::Think, "think"),
        (ToolKind::Fetch, "fetch"),
        (ToolKind::SwitchMode, "switch_mode"),
        (ToolKind::WebSearch, "web_search"),
        (ToolKind::Skill, "skill"),
        (ToolKind::Agent, "agent"),
        (ToolKind::Todos, "todos"),
        (ToolKind::Picture, "picture"),
        (ToolKind::Other, "other"),
    ];
    for (kind, name) in names {
        assert_eq!(to_json(&kind), json!(name));
        assert_eq!(ToolKind::from_name(name), kind);
    }
    assert_eq!(ToolKind::from_name("unknown_x"), ToolKind::Other);
    assert_eq!(ToolKind::from_name(""), ToolKind::Other);
}

#[test]
fn old_tool_json_still_reads() {
    assert_eq!(
        serde_json::from_value::<SessionEvent>(
            json!({"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read a.rs"}})
        )
        .unwrap(),
        SessionEvent::plain_tool_call("t1", "Read a.rs")
    );
    assert_eq!(
        serde_json::from_value::<SessionEvent>(
            json!({"type": "tool_result", "data": {"toolCallId": "t1", "ok": false}})
        )
        .unwrap(),
        SessionEvent::plain_tool_result("t1", false)
    );
    assert_eq!(
        serde_json::from_value::<Item>(
            json!({"type": "tool", "title": "Read a.rs", "ok": true, "toolCallId": "t1"})
        )
        .unwrap(),
        Item::plain_tool("Read a.rs", Some(true), Some("t1".into()))
    );
    // Without `todos`: none.
    let old = [
        json!({"type": "tool_call", "data": {"toolCallId": "t1", "title": "TaskList", "kind": "todos"}}),
        json!({"type": "tool_result", "data": {"toolCallId": "t1", "ok": true}}),
    ];
    for event in old {
        assert!(matches!(
            serde_json::from_value::<SessionEvent>(event).unwrap(),
            SessionEvent::ToolCall { todos: None, .. }
                | SessionEvent::ToolResult { todos: None, .. }
        ));
    }
    assert!(matches!(
        serde_json::from_value::<Item>(
            json!({"type": "tool", "title": "TaskList", "ok": true, "kind": "todos"})
        )
        .unwrap(),
        Item::Tool { todos: None, .. }
    ));
}

#[test]
fn fold_merges_tool_details() {
    let call = SessionEvent::ToolCall {
        tool_call_id: "t1".into(),
        title: "Edit src/main.rs".into(),
        kind: Some(ToolKind::Edit),
        target: Some("src/main.rs".into()),
        input: None,
        diff: Some(edit_diff()),
        todos: None,
        picture: None,
        truncated: true,
    };
    let merged = Item::Tool {
        title: "Edit src/main.rs".into(),
        ok: Some(true),
        tool_call_id: Some("t1".into()),
        kind: Some(ToolKind::Edit),
        target: Some("src/main.rs".into()),
        input: None,
        output: None,
        diff: Some(edit_diff()),
        todos: None,
        picture: None,
        truncated: true,
    };
    // A result with no details keeps the call's; `truncated` stays true (OR).
    assert_eq!(
        fold(&[call.clone(), SessionEvent::plain_tool_result("t1", true)]),
        vec![merged.clone()]
    );

    // A result's details replace the call's when they are not null; `output` is the result's.
    let new_diff = ToolDiff {
        path: "src/lib.rs".into(),
        old_text: None,
        new_text: "x".into(),
    };
    let result = SessionEvent::ToolResult {
        tool_call_id: "t1".into(),
        ok: false,
        output: Some("denied".into()),
        diff: Some(new_diff.clone()),
        title: Some("Write src/lib.rs".into()),
        kind: Some(ToolKind::Write),
        target: Some("src/lib.rs".into()),
        todos: None,
        picture: None,
        truncated: false,
    };
    assert_eq!(
        fold(&[call.clone(), result]),
        vec![Item::Tool {
            title: "Write src/lib.rs".into(),
            ok: Some(false),
            tool_call_id: Some("t1".into()),
            kind: Some(ToolKind::Write),
            target: Some("src/lib.rs".into()),
            input: None,
            output: Some("denied".into()),
            diff: Some(new_diff),
            todos: None,
            picture: None,
            truncated: true,
        }]
    );

    // A truncated result marks a call that was not.
    let plain_call = SessionEvent::plain_tool_call("t2", "Run x");
    let cut_result = SessionEvent::ToolResult {
        tool_call_id: "t2".into(),
        ok: true,
        output: Some("out".into()),
        diff: None,
        title: None,
        kind: None,
        target: None,
        todos: None,
        picture: None,
        truncated: true,
    };
    let items = fold(&[plain_call, cut_result]);
    assert!(matches!(
        &items[0],
        Item::Tool { truncated: true, output: Some(out), title, .. } if out == "out" && title == "Run x"
    ));
}

fn todos(
    op: TodoOp,
    id: Option<&str>,
    text: Option<&str>,
    status: Option<TodoStatus>,
) -> ToolTodos {
    ToolTodos {
        op,
        items: vec![TodoEntry {
            id: id.map(str::to_string),
            text: text.map(str::to_string),
            status,
        }],
    }
}

#[test]
fn tool_todos_serialize() {
    let cases = [
        (
            todos(
                TodoOp::Replace,
                None,
                Some("寫測試"),
                Some(TodoStatus::InProgress),
            ),
            json!({"op": "replace", "items": [{"id": null, "text": "寫測試", "status": "in_progress"}]}),
        ),
        (
            todos(
                TodoOp::Add,
                Some("3"),
                Some("回答"),
                Some(TodoStatus::Pending),
            ),
            json!({"op": "add", "items": [{"id": "3", "text": "回答", "status": "pending"}]}),
        ),
        (
            todos(TodoOp::Update, Some("1"), None, Some(TodoStatus::Completed)),
            json!({"op": "update", "items": [{"id": "1", "text": null, "status": "completed"}]}),
        ),
        (
            todos(TodoOp::Remove, Some("1"), None, None),
            json!({"op": "remove", "items": [{"id": "1", "text": null, "status": null}]}),
        ),
        (
            ToolTodos {
                op: TodoOp::Read,
                items: vec![],
            },
            json!({"op": "read", "items": []}),
        ),
    ];
    for (value, want) in cases {
        assert_eq!(to_json(&value), want);
        assert_eq!(serde_json::from_value::<ToolTodos>(want).unwrap(), value);
    }
    // The three statuses, and nothing else.
    for (status, name) in [
        (TodoStatus::Pending, "pending"),
        (TodoStatus::InProgress, "in_progress"),
        (TodoStatus::Completed, "completed"),
    ] {
        assert_eq!(to_json(&status), json!(name));
        assert_eq!(
            serde_json::from_value::<TodoStatus>(json!(name)).unwrap(),
            status
        );
    }
    assert!(serde_json::from_value::<TodoStatus>(json!("deleted")).is_err());
    assert!(serde_json::from_value::<TodoOp>(json!("create")).is_err());
}

#[test]
fn fold_merges_tool_todos() {
    let a = todos(TodoOp::Update, Some("1"), None, Some(TodoStatus::Completed));
    let b = todos(
        TodoOp::Add,
        Some("3"),
        Some("回答"),
        Some(TodoStatus::Pending),
    );
    let call = |todos: Option<ToolTodos>| SessionEvent::ToolCall {
        tool_call_id: "t1".into(),
        title: "TaskUpdate".into(),
        kind: Some(ToolKind::Todos),
        target: None,
        input: None,
        diff: None,
        todos,
        picture: None,
        truncated: false,
    };
    let result = |todos: Option<ToolTodos>| SessionEvent::ToolResult {
        tool_call_id: "t1".into(),
        ok: true,
        output: None,
        diff: None,
        title: None,
        kind: None,
        target: None,
        todos,
        picture: None,
        truncated: false,
    };
    let folded_todos = |events: &[SessionEvent]| match &fold(events)[..] {
        [Item::Tool { todos, .. }] => todos.clone(),
        other => panic!("not one tool item: {other:?}"),
    };
    // The call's, kept by a result without any.
    assert_eq!(
        folded_todos(&[call(Some(a.clone())), result(None)]),
        Some(a.clone())
    );
    // Only the result's.
    assert_eq!(
        folded_todos(&[call(None), result(Some(b.clone()))]),
        Some(b.clone())
    );
    // The result's replaces the call's.
    assert_eq!(
        folded_todos(&[call(Some(a)), result(Some(b.clone()))]),
        Some(b)
    );
}

#[test]
fn truncation_keeps_char_boundaries() {
    let exact = "a".repeat(MAX_INPUT_BYTES);
    assert_eq!(truncate(&exact, MAX_INPUT_BYTES), (exact.clone(), false));
    let over = "a".repeat(MAX_INPUT_BYTES + 1);
    assert_eq!(truncate(&over, MAX_INPUT_BYTES), (exact.clone(), true));
    // A three-byte character across the limit is left out whole.
    let mut wide = "a".repeat(MAX_INPUT_BYTES - 1);
    wide.push('繁');
    let (kept, cut) = truncate(&wide, MAX_INPUT_BYTES);
    assert!(cut);
    assert_eq!(kept, "a".repeat(MAX_INPUT_BYTES - 1));

    assert_eq!(MAX_INPUT_BYTES, 8192);
    assert_eq!(MAX_OUTPUT_BYTES, 32768);
    assert_eq!(MAX_OLD_TEXT_BYTES, 32768);
    assert_eq!(MAX_NEW_TEXT_BYTES, 32768);

    // The cutter applies each limit and remembers any cut.
    let mut cutter = Cutter::new();
    assert_eq!(cutter.input(Some(exact.clone())), Some(exact));
    assert_eq!(
        cutter
            .output(Some("o".repeat(MAX_OUTPUT_BYTES)))
            .unwrap()
            .len(),
        MAX_OUTPUT_BYTES
    );
    assert!(!cutter.truncated());
    let diff = cutter
        .diff(Some(ToolDiff {
            path: "p".into(),
            old_text: Some("é".repeat(MAX_OLD_TEXT_BYTES)),
            new_text: "n".into(),
        }))
        .unwrap();
    assert!(cutter.truncated());
    assert_eq!(diff.old_text.unwrap().len(), MAX_OLD_TEXT_BYTES);
    assert_eq!(diff.new_text, "n");

    let mut cutter = Cutter::new();
    let output = cutter
        .output(Some("x".repeat(MAX_OUTPUT_BYTES + 1)))
        .unwrap();
    assert_eq!(output.len(), MAX_OUTPUT_BYTES);
    assert!(cutter.truncated());

    let mut cutter = Cutter::new();
    let diff = cutter
        .diff(Some(ToolDiff {
            path: "p".into(),
            old_text: None,
            new_text: "y".repeat(MAX_NEW_TEXT_BYTES + 1),
        }))
        .unwrap();
    assert_eq!(diff.new_text.len(), MAX_NEW_TEXT_BYTES);
    assert!(cutter.truncated());
}

fn thinking(message_id: &str, delta: &str) -> SessionEvent {
    SessionEvent::Thinking {
        message_id: message_id.into(),
        delta: delta.into(),
    }
}

fn thought(text: &str, message_id: &str) -> Item {
    Item::Thinking {
        text: text.into(),
        message_id: Some(message_id.into()),
    }
}

#[test]
fn thinking_event_serializes_as_designed() {
    let event = thinking("m3", "Let me check the config first.");
    let json = json!({"type": "thinking",
                      "data": {"messageId": "m3", "delta": "Let me check the config first."}});
    assert_eq!(to_json(&event), json);
    assert_eq!(serde_json::from_value::<SessionEvent>(json).unwrap(), event);
}

#[test]
fn thinking_item_serializes_as_designed() {
    let item = thought("Let me check…", "m3");
    let json = json!({"type": "thinking", "text": "Let me check…", "messageId": "m3"});
    assert_eq!(to_json(&item), json);
    assert_eq!(serde_json::from_value::<Item>(json).unwrap(), item);
    let without = Item::Thinking {
        text: "x".into(),
        message_id: None,
    };
    assert_eq!(to_json(&without), json!({"type": "thinking", "text": "x"}));
    assert_eq!(
        serde_json::from_value::<Item>(json!({"type": "thinking", "text": "x"})).unwrap(),
        without
    );
}

#[test]
fn fold_joins_thinking() {
    let items = fold(&[
        thinking("m3", "A"),
        thinking("m3", "B"),
        thinking("m4", "C"),
        thinking("m4", "D"),
    ]);
    assert_eq!(items, [thought("AB\n\nCD", "m4")]);
    assert_eq!(
        to_json(&items[0]),
        json!({"type": "thinking", "text": "AB\n\nCD", "messageId": "m4"})
    );
    // The item's current id is compared, not its first one.
    assert_eq!(
        fold(&[
            thinking("m3", "A"),
            thinking("m4", "B"),
            thinking("m4", "C")
        ]),
        [thought("A\n\nBC", "m4")]
    );
}

#[test]
fn fold_keeps_thinking_apart() {
    assert_eq!(
        fold(&[thinking("m1", "a"), text("m1", "b"), thinking("m1", "c")]),
        [thought("a", "m1"), assistant("b", "m1"), thought("c", "m1")]
    );
    assert_eq!(
        fold(&[
            thinking("m1", "a"),
            tool_call("t1", "Read a"),
            thinking("m1", "b")
        ]),
        [
            thought("a", "m1"),
            tool("Read a", None, "t1"),
            thought("b", "m1")
        ]
    );
    assert_eq!(
        fold(&[text("m1", "a"), thinking("m1", "b"), text("m1", "c")]),
        [
            assistant("a", "m1"),
            thought("b", "m1"),
            assistant("c", "m1")
        ]
    );
}

#[test]
fn usage_event_serializes_as_designed() {
    let event = SessionEvent::Usage {
        used: 46210,
        size: 200000,
    };
    let json = json!({"type": "usage", "data": {"used": 46210, "size": 200000}});
    assert_eq!(to_json(&event), json);
    assert_eq!(serde_json::from_value::<SessionEvent>(json).unwrap(), event);
}

#[test]
fn usage_adds_no_item() {
    let usage = |used| SessionEvent::Usage { used, size: 200000 };
    let without = [
        text("m1", "a"),
        tool_call("t1", "Read a"),
        thinking("m2", "b"),
        text("m2", "c"),
    ];
    let with = [
        usage(1),
        text("m1", "a"),
        usage(2),
        tool_call("t1", "Read a"),
        usage(0),
        thinking("m2", "b"),
        usage(3),
        text("m2", "c"),
        usage(4),
    ];
    assert_eq!(fold(&with), fold(&without));
    assert_eq!(fold(&[usage(1)]), []);
}

/// The quota event of DESIGN-17 I1: one window that resets at a known time, one that does not.
fn quota_event() -> SessionEvent {
    SessionEvent::Quota {
        windows: vec![
            crate::quota::QuotaWindow {
                id: "5h".into(),
                label: "5h".into(),
                used_bp: 1500,
                resets_at: Some(1796979600),
            },
            crate::quota::QuotaWindow {
                id: "7d".into(),
                label: "7d".into(),
                used_bp: 8600,
                resets_at: None,
            },
        ],
        extra: None,
    }
}

#[test]
fn quota_event_serializes_as_designed() {
    let event = quota_event();
    let json = json!({"type": "quota", "data": {"windows": [
        {"id": "5h", "label": "5h", "usedBp": 1500, "resetsAt": 1796979600},
        {"id": "7d", "label": "7d", "usedBp": 8600, "resetsAt": null},
    ]}});
    assert_eq!(to_json(&event), json);
    assert_eq!(serde_json::from_value::<SessionEvent>(json).unwrap(), event);
}

#[test]
fn quota_adds_no_item() {
    let without = [text("m1", "a"), text("m1", "b")];
    let with = [text("m1", "a"), quota_event(), text("m1", "b")];
    assert_eq!(fold(&with), fold(&without));
    assert_eq!(fold(&[quota_event()]), []);
}

fn background_item(
    id: &str,
    kind: BackgroundKind,
    description: &str,
    started_at: Option<i64>,
) -> BackgroundItem {
    BackgroundItem {
        id: id.into(),
        kind,
        description: description.into(),
        started_at,
        stoppable: false,
    }
}

/// The background event of DESIGN-19 I1: a shell, a subagent, and a scheduled reply whose start
/// is not known. The shell can be stopped (PRD-20 I1).
fn background_event() -> SessionEvent {
    SessionEvent::Background {
        items: vec![
            BackgroundItem {
                stoppable: true,
                ..background_item(
                    "br20o1b8d",
                    BackgroundKind::Shell,
                    "Wait 30 seconds then print done",
                    Some(1796973435030),
                )
            },
            background_item(
                "a5200ea2cec6ebb4c",
                BackgroundKind::Subagent,
                "wait",
                Some(1796973435260),
            ),
            background_item("7b971670", BackgroundKind::Scheduled, "reply woke", None),
        ],
    }
}

#[test]
fn background_event_serializes_as_designed() {
    let event = background_event();
    let json: serde_json::Value = serde_json::from_str(
        r#"{"type":"background","data":{"items":[
  {"id":"br20o1b8d","kind":"shell","description":"Wait 30 seconds then print done","startedAt":1796973435030,"stoppable":true},
  {"id":"a5200ea2cec6ebb4c","kind":"subagent","description":"wait","startedAt":1796973435260,"stoppable":false},
  {"id":"7b971670","kind":"scheduled","description":"reply woke","startedAt":null,"stoppable":false}
]}}"#,
    )
    .unwrap();
    assert_eq!(to_json(&event), json);
    assert_eq!(serde_json::from_value::<SessionEvent>(json).unwrap(), event);

    let kinds = [
        (BackgroundKind::Subagent, "subagent"),
        (BackgroundKind::Shell, "shell"),
        (BackgroundKind::Monitor, "monitor"),
        (BackgroundKind::Scheduled, "scheduled"),
    ];
    for (kind, name) in kinds {
        assert_eq!(to_json(&kind), json!(name));
        assert_eq!(
            serde_json::from_value::<BackgroundKind>(json!(name)).unwrap(),
            kind
        );
    }
    assert_eq!(
        serde_json::from_value::<SessionEvent>(
            json!({"type": "background", "data": {"items": []}})
        )
        .unwrap(),
        SessionEvent::Background { items: vec![] }
    );
}

#[test]
fn background_item_without_stoppable_cannot_be_stopped() {
    let item: BackgroundItem = serde_json::from_value(
        json!({"id": "x", "kind": "shell", "description": "", "startedAt": null}),
    )
    .unwrap();
    assert_eq!(item, background_item("x", BackgroundKind::Shell, "", None));
    assert!(!item.stoppable);
}

#[test]
fn reply_arrived_event_serializes_as_designed() {
    let event = SessionEvent::ReplyArrived {};
    let json = json!({"type": "reply_arrived", "data": {}});
    assert_eq!(to_json(&event), json);
    assert_eq!(serde_json::from_value::<SessionEvent>(json).unwrap(), event);
}

#[test]
fn background_and_reply_arrived_add_no_item() {
    let without = [text("m1", "a"), text("m1", "b")];
    let with = [
        text("m1", "a"),
        background_event(),
        SessionEvent::ReplyArrived {},
        text("m1", "b"),
    ];
    assert_eq!(fold(&with), fold(&without));
    assert_eq!(fold(&with), [assistant("ab", "m1")]);
    assert_eq!(
        fold(&[background_event(), SessionEvent::ReplyArrived {}]),
        []
    );
}

#[test]
fn hub_commands_name_their_text() {
    let bare = HubCommand::Compact { instruction: None };
    assert_eq!(bare.name(), "compact");
    assert_eq!(bare.args(), None);
    assert_eq!(command::text_of(&bare), "/compact");
    let told = HubCommand::Compact {
        instruction: Some("keep the API design".into()),
    };
    assert_eq!(told.name(), "compact");
    assert_eq!(told.args(), Some("keep the API design"));
    assert_eq!(command::text_of(&told), "/compact keep the API design");
}

#[test]
fn commands_list_compact() {
    let spec = command::find("compact").unwrap();
    assert_eq!(spec.name, "compact");
    assert_eq!(spec.args, "[instructions]");
    assert_eq!(
        spec.description,
        "Summarize the conversation to free up context"
    );
    assert_eq!(spec.label, "Compact");
    assert_eq!(spec.noun, "compaction");
    assert!(spec.cancellable);
    assert!(spec.exclusive);
    let Runs::Agent(build) = spec.runs else {
        panic!("the agent runs it");
    };
    assert_eq!(build(None), HubCommand::Compact { instruction: None });
    assert_eq!(
        build(Some("x".into())),
        HubCommand::Compact {
            instruction: Some("x".into())
        }
    );
    for name in ["Compact", "compactx", "plan", ""] {
        assert!(command::find(name).is_none(), "{name:?}");
    }
}

#[test]
fn commands_list_resume_for_the_web_app() {
    let spec = command::find("resume").unwrap();
    assert_eq!(spec.args, "[search]");
    assert_eq!(
        spec.description,
        "Go back to an earlier conversation in this folder"
    );
    assert_eq!(spec.label, "Resume");
    assert_eq!(spec.noun, "resume");
    assert!(!spec.cancellable);
    assert!(!spec.exclusive);
    assert!(matches!(spec.runs, Runs::Web));
}

#[test]
fn commands_list_plugins_for_the_web_app() {
    let spec = command::find("plugins").unwrap();
    assert_eq!(spec.args, "[search]");
    assert_eq!(spec.description, "Choose this project's plugins");
    assert_eq!(spec.label, "Plugins");
    assert_eq!(spec.noun, "plugins");
    assert!(!spec.cancellable);
    assert!(!spec.exclusive);
    assert!(matches!(spec.runs, Runs::Web));
}

#[test]
fn commands_list_reload_for_the_web_app() {
    let spec = command::find("reload").unwrap();
    assert_eq!(spec.args, "");
    assert_eq!(
        spec.description,
        "Restart the agent so it uses changed settings"
    );
    assert_eq!(spec.label, "Reload");
    assert_eq!(spec.noun, "reload");
    assert!(!spec.cancellable);
    assert!(!spec.exclusive);
    assert!(matches!(spec.runs, Runs::Web));
    assert_eq!(command::COMMANDS.last().unwrap().name, "reload");
}

#[test]
fn every_hub_command_has_a_spec() {
    // One example of each variant; a new variant must be added here.
    let examples = [
        HubCommand::Compact { instruction: None },
        HubCommand::Compact {
            instruction: Some("keep x".into()),
        },
    ];
    for cmd in &examples {
        match cmd {
            HubCommand::Compact { .. } => {}
        }
        let spec = command::spec_of(cmd);
        assert_eq!(spec.name, cmd.name());
        let Runs::Agent(build) = spec.runs else {
            panic!("{} is not run by the agent", spec.name);
        };
        assert_eq!(build(cmd.args().map(String::from)), *cmd);
    }
    let mut names: Vec<_> = command::COMMANDS.iter().map(|spec| spec.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), command::COMMANDS.len());
}

/// A live session that overrides nothing it need not.
struct Bare;

#[async_trait::async_trait]
impl LiveSession for Bare {
    fn agent_session_id(&self) -> &str {
        "8f1c"
    }
    async fn next_event(&mut self) -> Option<SessionEvent> {
        std::future::pending().await
    }
    async fn prompt(&mut self, _prompt: &Prompt) -> Result<(), DriverError> {
        Ok(())
    }
    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }
    async fn answer(&mut self, _request_id: &str, _answer: Answer) -> Result<(), DriverError> {
        Ok(())
    }
    async fn set_model(&mut self, _model: &str) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }
    async fn set_mode(&mut self, _mode: &str) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }
    async fn close(&mut self) {}
    fn kill(&mut self) {}
}

#[tokio::test]
async fn run_command_is_not_supported_by_default() {
    let mut live = Bare;
    assert_eq!(
        live.run_command(&HubCommand::Compact { instruction: None })
            .await,
        Err(DriverError::Rejected("compact is not supported".into()))
    );
    let next = tokio::time::timeout(std::time::Duration::from_millis(20), live.next_event()).await;
    assert!(next.is_err(), "an event came: {next:?}");
}

#[tokio::test(start_paused = true)]
async fn list_existing_is_none_by_default() {
    let mut live = Bare;
    assert!(matches!(live.list_existing().await, Ok(None)));
    let next = tokio::time::timeout(std::time::Duration::from_millis(20), live.next_event()).await;
    assert!(next.is_err(), "an event came: {next:?}");
}

#[tokio::test(start_paused = true)]
async fn rename_defaults_to_not_supported() {
    let home = tempfile::tempdir().unwrap();
    let env = crate::AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let driver: &dyn SessionDriver = &UNSUPPORTED;
    assert_eq!(
        driver
            .rename(
                ctx,
                "8f1c2a4e-0000-4000-8000-000000000001",
                home.path(),
                "x"
            )
            .await,
        Ok(Renamed::NotSupported)
    );
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);

    let mut live = Bare;
    assert!(matches!(live.rename("x").await, Ok(None)));
    let next = tokio::time::timeout(std::time::Duration::from_millis(20), live.next_event()).await;
    assert!(next.is_err(), "an event came: {next:?}");
}

#[test]
fn io_error_text() {
    assert_eq!(
        DriverError::Io("disk full".into()).to_string(),
        "couldn't write the agent's record: disk full"
    );
}

#[tokio::test]
async fn stop_task_is_refused_by_default() {
    let mut live = Bare;
    assert!(matches!(
        live.stop_task("b1").await,
        Err(DriverError::Rejected(m)) if m == "this agent cannot stop a single task"
    ));
    let next = tokio::time::timeout(std::time::Duration::from_millis(20), live.next_event()).await;
    assert!(next.is_err(), "an event came: {next:?}");
}

fn compaction(trigger: Trigger, state: Option<CompactionState>) -> Item {
    Item::Compaction { trigger, state }
}

#[test]
fn compaction_events_serialize_as_designed() {
    let cases = [
        (
            SessionEvent::CompactStarted {
                trigger: Trigger::Manual,
            },
            json!({"type": "compact_started", "data": {"trigger": "manual"}}),
        ),
        (
            SessionEvent::CompactStarted {
                trigger: Trigger::Auto,
            },
            json!({"type": "compact_started", "data": {"trigger": "auto"}}),
        ),
        (
            SessionEvent::CompactEnded { ok: true },
            json!({"type": "compact_ended", "data": {"ok": true}}),
        ),
        (
            SessionEvent::CompactEnded { ok: false },
            json!({"type": "compact_ended", "data": {"ok": false}}),
        ),
    ];
    for (event, want) in cases {
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);
    }
}

#[test]
fn compaction_items_serialize_as_designed() {
    let cases = [
        (
            compaction(Trigger::Manual, Some(CompactionState::Pending)),
            json!({"type": "compaction", "trigger": "manual", "state": "pending"}),
        ),
        (
            compaction(Trigger::Manual, Some(CompactionState::Failed)),
            json!({"type": "compaction", "trigger": "manual", "state": "failed"}),
        ),
        (
            compaction(Trigger::Auto, None),
            json!({"type": "compaction", "trigger": "auto"}),
        ),
    ];
    for (item, want) in cases {
        assert_eq!(to_json(&item), want);
        assert_eq!(serde_json::from_value::<Item>(want).unwrap(), item);
    }
}

#[test]
fn folder_marks_compactions() {
    let started = |trigger| SessionEvent::CompactStarted { trigger };
    let ended = |ok| SessionEvent::CompactEnded { ok };
    let pending = Some(CompactionState::Pending);
    let failed = Some(CompactionState::Failed);

    let mut folder = Folder::new();
    folder.push_event(&started(Trigger::Manual));
    assert_eq!(folder.items(), [compaction(Trigger::Manual, pending)]);
    folder.push_event(&ended(true));
    assert_eq!(folder.items(), [compaction(Trigger::Manual, None)]);

    assert_eq!(
        fold(&[started(Trigger::Manual), ended(false)]),
        [compaction(Trigger::Manual, failed)]
    );

    // None pending: nothing changes.
    assert_eq!(fold(&[ended(true)]), []);
    assert_eq!(
        fold(&[started(Trigger::Auto), ended(true), ended(false)]),
        [compaction(Trigger::Auto, None)]
    );

    // Two pending: only the last one.
    assert_eq!(
        fold(&[started(Trigger::Auto), started(Trigger::Auto), ended(true)]),
        [
            compaction(Trigger::Auto, pending),
            compaction(Trigger::Auto, None)
        ]
    );
}

#[test]
fn folder_fails_compactions_left_open_at_turn_end() {
    let failed = Some(CompactionState::Failed);
    assert_eq!(
        fold(&[
            SessionEvent::CompactStarted {
                trigger: Trigger::Auto
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]),
        [compaction(Trigger::Auto, failed)]
    );
    assert_eq!(
        fold(&[
            SessionEvent::CompactStarted {
                trigger: Trigger::Manual
            },
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "boom".into(),
            }),
        ]),
        [
            compaction(Trigger::Manual, failed),
            Item::Notice {
                text: "This turn failed: boom".into(),
            },
        ]
    );
    assert_eq!(
        fold(&[
            SessionEvent::CompactStarted {
                trigger: Trigger::Manual
            },
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]),
        [
            compaction(Trigger::Manual, failed),
            Item::Notice {
                text: "Interrupted.".into(),
            },
        ]
    );
    // One that already succeeded stays so.
    assert_eq!(
        fold(&[
            SessionEvent::CompactStarted {
                trigger: Trigger::Auto
            },
            SessionEvent::CompactEnded { ok: true },
            SessionEvent::CompactStarted {
                trigger: Trigger::Auto
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]),
        [
            compaction(Trigger::Auto, None),
            compaction(Trigger::Auto, failed)
        ]
    );
}

#[test]
fn folder_keeps_compactions_in_place() {
    assert_eq!(
        fold(&[
            tool_call("t1", "Read a"),
            tool_result("t1", true),
            SessionEvent::CompactStarted {
                trigger: Trigger::Auto
            },
            SessionEvent::CompactEnded { ok: true },
            tool_call("t2", "Read b"),
        ]),
        [
            tool("Read a", Some(true), "t1"),
            compaction(Trigger::Auto, None),
            tool("Read b", None, "t2"),
        ]
    );
}

const PICTURE_ID: &str = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";

fn picture_call(id: &str, title: Option<&str>) -> SessionEvent {
    SessionEvent::ToolCall {
        tool_call_id: id.into(),
        title: title.unwrap_or("flow.html").into(),
        kind: Some(ToolKind::Picture),
        target: Some(title.unwrap_or("flow.html").into()),
        input: Some("{\n  \"path\": \"C:\\\\d\\\\flow.html\"\n}".into()),
        diff: None,
        todos: None,
        picture: Some(Box::new(PictureCall {
            path: "C:\\d\\flow.html".into(),
            title: title.map(Into::into),
        })),
        truncated: false,
    }
}

fn picture_result(id: &str, ok: bool, output: &str, shown: Option<&str>) -> SessionEvent {
    SessionEvent::ToolResult {
        tool_call_id: id.into(),
        ok,
        output: Some(output.into()),
        diff: None,
        title: None,
        kind: Some(ToolKind::Picture),
        target: None,
        todos: None,
        picture: shown.map(|id| Box::new(PictureShown { id: id.into() })),
        truncated: false,
    }
}

#[test]
fn picture_json_shapes() {
    let shown = agent_mcp_sentence();
    let call = picture_call("toolu_01", Some("Pinia vs composable"));
    assert_eq!(
        to_json(&call),
        json!({"type":"tool_call","data":{"toolCallId":"toolu_01","title":"Pinia vs composable","kind":"picture","target":"Pinia vs composable","input":"{\n  \"path\": \"C:\\\\d\\\\flow.html\"\n}","diff":null,"todos":null,"picture":{"path":"C:\\d\\flow.html","title":"Pinia vs composable"},"truncated":false}})
    );
    // A picture without a title: `title` is written as null, not left out.
    assert_eq!(
        to_json(&picture_call("toolu_02", None))["data"]["picture"],
        json!({"path":"C:\\d\\flow.html","title":null})
    );
    let result = picture_result("toolu_01", true, &shown, Some(PICTURE_ID));
    assert_eq!(
        to_json(&result),
        json!({"type":"tool_result","data":{"toolCallId":"toolu_01","ok":true,"output":shown,"diff":null,"title":null,"kind":"picture","target":null,"todos":null,"picture":{"id":PICTURE_ID},"truncated":false}})
    );
    let item = fold(&[call.clone(), result.clone()]);
    assert_eq!(
        to_json(&item[0])["picture"],
        json!({"id":PICTURE_ID,"path":"C:\\d\\flow.html","title":"Pinia vs composable"})
    );
    let pending = fold(&[picture_call("toolu_02", None)]);
    assert_eq!(
        to_json(&pending[0])["picture"],
        json!({"id":null,"path":"C:\\d\\flow.html","title":null})
    );
    // And back.
    for event in [call, result] {
        assert_eq!(
            serde_json::from_value::<SessionEvent>(to_json(&event)).unwrap(),
            event
        );
    }
    for item in [&item[0], &pending[0]] {
        assert_eq!(
            &serde_json::from_value::<Item>(to_json(item)).unwrap(),
            item
        );
    }
    // Without a picture there is no `picture` key at all.
    assert!(
        to_json(&SessionEvent::plain_tool_call("t1", "Read a.rs"))["data"]
            .get("picture")
            .is_none()
    );
    assert!(
        to_json(&SessionEvent::plain_tool_result("t1", true))["data"]
            .get("picture")
            .is_none()
    );
    assert!(
        to_json(&Item::plain_tool(
            "Read a.rs",
            Some(true),
            Some("t1".into())
        ))
        .get("picture")
        .is_none()
    );
    // Older JSON without it reads as none.
    assert!(matches!(
        serde_json::from_value::<SessionEvent>(
            json!({"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read a.rs", "kind": "read"}})
        )
        .unwrap(),
        SessionEvent::ToolCall { picture: None, .. }
    ));
    assert!(matches!(
        serde_json::from_value::<SessionEvent>(
            json!({"type": "tool_result", "data": {"toolCallId": "t1", "ok": true}})
        )
        .unwrap(),
        SessionEvent::ToolResult { picture: None, .. }
    ));
    assert!(matches!(
        serde_json::from_value::<Item>(json!({"type": "tool", "title": "Read a.rs", "ok": true}))
            .unwrap(),
        Item::Tool { picture: None, .. }
    ));
}

fn agent_mcp_sentence() -> String {
    crate::agent_mcp::picture_shown(PICTURE_ID)
}

fn picture_of(item: &Item) -> (Option<bool>, Option<String>, Option<ToolPicture>) {
    match item {
        Item::Tool {
            ok,
            output,
            picture,
            ..
        } => (*ok, output.clone(), picture.as_deref().cloned()),
        other => panic!("not a tool item: {other:?}"),
    }
}

#[test]
fn folder_merges_picture() {
    let titled = |id: Option<&str>| ToolPicture {
        id: id.map(Into::into),
        path: "C:\\d\\flow.html".into(),
        title: Some("Pinia vs composable".into()),
    };
    let call = picture_call("toolu_01", Some("Pinia vs composable"));
    // A call and its picture.
    let items = fold(&[
        call.clone(),
        picture_result("toolu_01", true, &agent_mcp_sentence(), Some(PICTURE_ID)),
    ]);
    assert_eq!(
        picture_of(&items[0]),
        (
            Some(true),
            Some(agent_mcp_sentence()),
            Some(titled(Some(PICTURE_ID)))
        )
    );
    // The result's null title and target keep the call's.
    assert!(matches!(
        &items[0],
        Item::Tool { title, kind: Some(ToolKind::Picture), target: Some(target), .. }
            if title == "Pinia vs composable" && target == "Pinia vs composable"
    ));
    // A failed call: no id, the reason is the output.
    let reason = "Pictures cannot load anything from outside: https://cdn.example/x.js. Use /picture-lib/... or put it inline.";
    let items = fold(&[
        call.clone(),
        picture_result("toolu_01", false, reason, None),
    ]);
    assert_eq!(
        picture_of(&items[0]),
        (Some(false), Some(reason.into()), Some(titled(None)))
    );
    // A call alone.
    let items = fold(std::slice::from_ref(&call));
    assert_eq!(picture_of(&items[0]), (None, None, Some(titled(None))));
    // A result with a picture never makes one for a call that had none.
    let items = fold(&[
        SessionEvent::plain_tool_call("t1", "Read a.rs"),
        picture_result("t1", true, &agent_mcp_sentence(), Some(PICTURE_ID)),
    ]);
    assert_eq!(
        picture_of(&items[0]),
        (Some(true), Some(agent_mcp_sentence()), None)
    );
}

#[test]
fn prompt_events_json() {
    let cases = [
        (
            SessionEvent::PromptTaken {
                prompt_id: "p3".into(),
                mid_turn: true,
            },
            r#"{"type":"prompt_taken","data":{"promptId":"p3","midTurn":true}}"#,
        ),
        (
            SessionEvent::PromptDropped {
                prompt_id: "p3".into(),
                reason: None,
            },
            r#"{"type":"prompt_dropped","data":{"promptId":"p3","reason":null}}"#,
        ),
        (
            SessionEvent::PromptDropped {
                prompt_id: "p3".into(),
                reason: Some("Claude Code dropped this message".into()),
            },
            r#"{"type":"prompt_dropped","data":{"promptId":"p3","reason":"Claude Code dropped this message"}}"#,
        ),
        (
            SessionEvent::PromptDeferred {
                prompt_id: "p3".into(),
            },
            r#"{"type":"prompt_deferred","data":{"promptId":"p3"}}"#,
        ),
    ];
    for (event, want) in cases {
        assert_eq!(serde_json::to_string(&event).unwrap(), want);
        assert_eq!(serde_json::from_str::<SessionEvent>(want).unwrap(), event);
    }
}

#[test]
fn user_item_mid_turn_json() {
    let item = |mid_turn| Item::User {
        text: "Use plan B".into(),
        sent: true,
        mid_turn,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    };
    let cases = [
        (
            item(true),
            r#"{"type":"user","text":"Use plan B","midTurn":true}"#,
        ),
        (item(false), r#"{"type":"user","text":"Use plan B"}"#),
    ];
    for (item, want) in cases {
        assert_eq!(serde_json::to_string(&item).unwrap(), want);
        assert_eq!(serde_json::from_str::<Item>(want).unwrap(), item);
    }
}

#[test]
fn folder_mid_turn_user() {
    let mut folder = Folder::new();
    for event in [
        SessionEvent::PromptTaken {
            prompt_id: "p1".into(),
            mid_turn: true,
        },
        SessionEvent::PromptDropped {
            prompt_id: "p2".into(),
            reason: None,
        },
        SessionEvent::PromptDeferred {
            prompt_id: "p3".into(),
        },
    ] {
        folder.push_event(&event);
    }
    assert_eq!(folder.items(), []);
    folder.push_mid_turn_user("Use plan B");
    assert_eq!(
        folder.items(),
        [Item::User {
            text: "Use plan B".into(),
            sent: true,
            mid_turn: true,
            pictures: Vec::new(),
            mail: None,
            notes: Vec::new(),
        }]
    );
}

#[tokio::test(start_paused = true)]
async fn mid_turn_methods_are_refused_by_default() {
    let mut live = Bare;
    assert_eq!(
        live.add_prompt("p1", &Prompt::from("hi")).await,
        Err(DriverError::Rejected(
            "this agent cannot take a message while it works".into()
        ))
    );
    for force in [false, true] {
        assert!(matches!(
            live.send_now(force).await,
            Err(DriverError::Rejected(m)) if m == "this agent cannot read messages at once"
        ));
    }
    assert!(!live.can_send_now());
    let next = tokio::time::timeout(std::time::Duration::from_millis(20), live.next_event()).await;
    assert!(next.is_err(), "an event came: {next:?}");
}

#[test]
fn variables_are_not_shown() {
    let variables = Variables([("FAKE_NAME".into(), "fake-secret".into())].into());
    let spec = StartSpec {
        cwd: "w".into(),
        resume: None,
        agent_mcp: None,
        plugins: None,
        variables: variables.clone(),
    };
    for shown in [format!("{variables:?}"), format!("{spec:?} {spec:#?}")] {
        assert!(shown.contains("<hidden>"), "{shown}");
        assert!(!shown.contains("FAKE_NAME"), "{shown}");
        assert!(!shown.contains("fake-secret"), "{shown}");
    }
}

#[test]
fn variables_win_over_inherited_ones() {
    let mut cmd = tokio::process::Command::new("agent");
    Variables::default().give_to(&mut cmd);
    assert_eq!(cmd.as_std().get_envs().count(), 0);
    // Every process has this one, with another value.
    let variables = Variables([("PATH".into(), "fake".into())].into());
    variables.give_to(&mut cmd);
    let envs: Vec<_> = cmd.as_std().get_envs().collect();
    assert_eq!(envs, [("PATH".as_ref(), Some("fake".as_ref()))]);
}

#[test]
fn an_option_has_a_role_only_when_it_is_known() {
    for (role, want) in [
        (
            Some(OptionRole::Once),
            json!({"id": "a", "label": "A", "role": "once"}),
        ),
        (
            Some(OptionRole::Always),
            json!({"id": "a", "label": "A", "role": "always"}),
        ),
        (None, json!({"id": "a", "label": "A"})),
    ] {
        let option = RequestOption {
            role,
            ..option("a", "A")
        };
        assert_eq!(to_json(&option), want);
        assert_eq!(
            serde_json::from_value::<RequestOption>(want).unwrap(),
            option
        );
    }
}

#[test]
fn a_closed_request_says_when_the_lead_answered() {
    for by in [Some(AnsweredBy::Lead), None] {
        let event = SessionEvent::RequestClosed {
            request_id: "q1".into(),
            outcome: RequestOutcome::Answered,
            label: Some("Allow once".into()),
            by,
        };
        let mut data = json!({"requestId": "q1", "outcome": "answered", "label": "Allow once"});
        let mut item = json!({"type": "request", "kind": "permission", "title": "Run x",
            "label": "Allow once"});
        if by.is_some() {
            data["by"] = json!("lead");
            item["by"] = json!("lead");
        }
        let want = json!({"type": "request_closed", "data": data});
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);

        let items = fold(&[request_event("q1", RequestKind::Permission, "Run x"), event]);
        assert_eq!(serde_json::to_value(&items).unwrap(), json!([item]));
        let read: Vec<Item> = serde_json::from_value(json!([item])).unwrap();
        assert_eq!(read, items);
    }
}

#[test]
fn a_team_card_is_only_for_the_tools_of_a_team() {
    let mut cutter = Cutter::new();
    for tool in crate::agent_mcp::TEAM_TOOLS {
        let input = json!({"worker": "01MB"});
        assert_eq!(
            team_card(tool, &input, &mut cutter),
            Some((tool.to_string(), input_json(&input).unwrap()))
        );
        // Codex may give no arguments.
        assert_eq!(
            team_card(tool, &serde_json::Value::Null, &mut cutter),
            Some((tool.to_string(), "{}".to_string()))
        );
    }
    for tool in ["render_html", "list_sessions", "send_message", ""] {
        assert_eq!(team_card(tool, &json!({}), &mut cutter), None, "{tool}");
    }
    assert!(!cutter.truncated());
    assert_eq!(to_json(&ToolKind::Team), "team");
    assert_eq!(ToolKind::from_name("team"), ToolKind::Team);
}

#[test]
fn a_team_card_keeps_its_input_whole_json() {
    let card = |arguments: &serde_json::Value| {
        let mut cutter = Cutter::new();
        let (_, input) = team_card("ask_user", arguments, &mut cutter).unwrap();
        assert!(cutter.truncated());
        assert!(input.len() <= MAX_INPUT_BYTES, "{}", input.len());
        let read: serde_json::Value = serde_json::from_str(&input).unwrap();
        (read, input.len())
    };
    // Texts that take one, two, three and six bytes of JSON for each character or more.
    for piece in ["a", "\"\n\\", "測", "\u{1}", "a\"測\u{1}"] {
        let note = piece.repeat(60 * 1024 / piece.len());
        let (read, len) = card(&json!({"worker": "01MB", "request": "g1-q1", "note": note}));
        assert_eq!(read["worker"], "01MB");
        assert_eq!(read["request"], "g1-q1");
        let kept = read["note"].as_str().unwrap();
        assert!(note.starts_with(kept));
        // No more than the character that did not fit is lost.
        assert!(len > MAX_INPUT_BYTES - 6, "{len}");
    }
    // Two long ones, one of them deeper.
    let long = "b".repeat(20 * 1024);
    let (read, _) = card(&json!({"worker": "01MB", "more": [{"note": long}], "note": long}));
    assert_eq!(read["worker"], "01MB");
    // Nothing to cut.
    let (read, _) = card(&json!({"numbers": vec![1; 5000]}));
    assert_eq!(read, json!({}));

    // As long as it may be: nothing is cut.
    let mut cutter = Cutter::new();
    let empty = input_json(&json!({"note": ""})).unwrap().len();
    let fits = json!({"note": "a".repeat(MAX_INPUT_BYTES - empty)});
    let (_, input) = team_card("ask_user", &fits, &mut cutter).unwrap();
    assert_eq!(input.len(), MAX_INPUT_BYTES);
    assert!(!cutter.truncated());
}
