use serde_json::json;

use super::*;

fn to_json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn events_serialize_as_designed() {
    let cases = [
        (
            SessionEvent::Text {
                message_id: "m3".into(),
                delta: "我先讀".into(),
            },
            json!({"type": "text", "data": {"messageId": "m3", "delta": "我先讀"}}),
        ),
        (
            SessionEvent::ToolCall {
                tool_call_id: "t1".into(),
                title: "Read src/main.rs".into(),
            },
            json!({"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read src/main.rs"}}),
        ),
        (
            SessionEvent::ToolResult {
                tool_call_id: "t1".into(),
                ok: true,
            },
            json!({"type": "tool_result", "data": {"toolCallId": "t1", "ok": true}}),
        ),
    ];
    for (event, want) in cases {
        assert_eq!(to_json(&event), want);
        assert_eq!(serde_json::from_value::<SessionEvent>(want).unwrap(), event);
    }
}

#[test]
fn items_serialize_as_designed() {
    let cases = [
        (
            Item::User { text: "hi".into() },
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
            Item::Tool {
                title: "Read src/main.rs".into(),
                ok: Some(true),
                tool_call_id: Some("t1".into()),
            },
            json!({"type": "tool", "title": "Read src/main.rs", "ok": true, "toolCallId": "t1"}),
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
    let tool = Item::Tool {
        title: "Run b".into(),
        ok: None,
        tool_call_id: None,
    };
    let value = to_json(&tool);
    assert_eq!(value, json!({"type": "tool", "title": "Run b", "ok": null}));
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
